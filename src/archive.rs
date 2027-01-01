//! Deterministic static archive merging for `--emit-runtime` and
//! `--static-library`.
//!
//! Runtime C libraries (`sqlite`, `brotli`, `ring`, `bigint`) ship as separate
//! archives beside the Rust runtime archives so they are not duplicated across
//! application, library, and profile runtimes. Merging preserves single-archive
//! outputs without requiring `ar` on `PATH`.
use std::collections::HashMap;
use std::error::Error;
use std::path::Path;

const MAGIC: &[u8; 8] = b"!<arch>\n";
const HEADER_LEN: usize = 60;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// Combine `inputs` into one deterministic archive at `output`.
/// Supports GNU `ar` archives (Linux ELF), BSD `ar` archives (macOS Mach-O),
/// and Windows MSVC COFF `.lib` archives.
pub(crate) fn merge_archives(inputs: &[&Path], output: &Path) -> Result<()> {
    let mut buffers = Vec::with_capacity(inputs.len());
    for path in inputs {
        let bytes =
            std::fs::read(path).map_err(|e| format!("reading archive {}: {e}", path.display()))?;
        if !bytes.starts_with(MAGIC) {
            return Err(format!("{} is not an ar archive", path.display()).into());
        }
        buffers.push((path.to_path_buf(), bytes));
    }
    let merged = merge_bytes(&buffers)?;
    std::fs::write(output, merged)
        .map_err(|e| format!("writing merged archive {}: {e}", output.display()))?;
    Ok(())
}

/// Pure in-memory archive merge, exposed for unit testing.
fn merge_bytes(inputs: &[(std::path::PathBuf, Vec<u8>)]) -> Result<Vec<u8>> {
    if inputs.is_empty() {
        return Ok(MAGIC.to_vec());
    }
    if inputs.iter().any(|(_, bytes)| is_bsd_archive(bytes)) {
        merge_bsd(inputs)
    } else if inputs.iter().any(|(_, bytes)| is_coff_archive(bytes)) {
        merge_coff(inputs)
    } else {
        merge_gnu(inputs)
    }
}

fn is_coff_archive(bytes: &[u8]) -> bool {
    let Some(first) = bytes.get(MAGIC.len()..MAGIC.len() + HEADER_LEN) else {
        return false;
    };
    if trim_end_spaces(&first[..16]) != b"/" {
        return false;
    }
    let Ok(size) = parse_decimal(&first[48..58]) else {
        return false;
    };
    let Some(second_pos) = (MAGIC.len() + HEADER_LEN).checked_add(padded_len(size)) else {
        return false;
    };
    let Some(second) = bytes.get(second_pos..second_pos + HEADER_LEN) else {
        return false;
    };
    trim_end_spaces(&second[..16]) == b"/"
}

fn is_bsd_archive(bytes: &[u8]) -> bool {
    let Some(header) = bytes.get(MAGIC.len()..MAGIC.len() + HEADER_LEN) else {
        return false;
    };
    let raw_name = &header[..16];
    if raw_name.starts_with(b"__.SYMDEF") {
        return true;
    }
    if let Some(rest) = raw_name.strip_prefix(b"#1/")
        && let Ok(len) = parse_decimal(rest)
        && let Some(name) = bytes.get(MAGIC.len() + HEADER_LEN..MAGIC.len() + HEADER_LEN + len)
    {
        return name.starts_with(b"__.SYMDEF");
    }
    false
}

fn parse_decimal(bytes: &[u8]) -> Result<usize> {
    let text = std::str::from_utf8(bytes)?.trim();
    text.parse::<usize>()
        .map_err(|e| format!("invalid archive decimal field `{text}`: {e}").into())
}

struct Member<'a> {
    name: Vec<u8>,
    data: &'a [u8],
    symbols: Vec<Vec<u8>>,
}

fn merge_gnu<'a>(inputs: &'a [(std::path::PathBuf, Vec<u8>)]) -> Result<Vec<u8>> {
    let mut members: Vec<Member<'a>> = Vec::new();
    for (path, bytes) in inputs {
        parse_gnu(bytes, &mut members)
            .map_err(|e| format!("parsing GNU archive {}: {e}", path.display()))?;
    }

    // Build extended filename table (`//`) for names longer than 15 bytes or
    // containing spaces/slashes.
    let mut strtab: Vec<u8> = Vec::new();
    let mut header_names: Vec<[u8; 16]> = Vec::with_capacity(members.len());
    for member in &members {
        if member.name.len() <= 15 && !member.name.contains(&b'/') && !member.name.contains(&b' ') {
            let mut field = [b' '; 16];
            field[..member.name.len()].copy_from_slice(&member.name);
            field[member.name.len()] = b'/';
            header_names.push(field);
        } else {
            let offset = strtab.len();
            strtab.extend_from_slice(&member.name);
            strtab.extend_from_slice(b"/\n");
            let label = format!("/{offset}");
            let mut field = [b' '; 16];
            field[..label.len()].copy_from_slice(label.as_bytes());
            header_names.push(field);
        }
    }

    let total_symbols: usize = members.iter().map(|m| m.symbols.len()).sum();
    let symbol_names_bytes: usize = members
        .iter()
        .flat_map(|m| m.symbols.iter())
        .map(|s| s.len() + 1)
        .sum();
    let symtab_body_len = if total_symbols > 0 {
        4 + 4 * total_symbols + symbol_names_bytes
    } else {
        0
    };
    let symtab_total = if total_symbols > 0 {
        HEADER_LEN + padded_len(symtab_body_len)
    } else {
        0
    };
    let strtab_total = if !strtab.is_empty() {
        HEADER_LEN + padded_len(strtab.len())
    } else {
        0
    };

    // Compute final member byte offsets so symbol table entries point to them.
    let mut offset = MAGIC.len() + symtab_total + strtab_total;
    let mut member_offsets = Vec::with_capacity(members.len());
    for member in &members {
        member_offsets.push(offset);
        offset += HEADER_LEN + padded_len(member.data.len());
    }
    if offset > u32::MAX as usize {
        return Err("merged GNU archive exceeds 32-bit symbol table range".into());
    }

    let mut out = Vec::with_capacity(offset);
    out.extend_from_slice(MAGIC);

    if total_symbols > 0 {
        let mut sym_name = [b' '; 16];
        sym_name[0] = b'/';
        write_header(&mut out, &sym_name, symtab_body_len);
        out.extend_from_slice(&(total_symbols as u32).to_be_bytes());
        for (member, &member_offset) in members.iter().zip(&member_offsets) {
            for _ in &member.symbols {
                out.extend_from_slice(&(member_offset as u32).to_be_bytes());
            }
        }
        for member in &members {
            for sym in &member.symbols {
                out.extend_from_slice(sym);
                out.push(0);
            }
        }
        if !symtab_body_len.is_multiple_of(2) {
            out.push(b'\n');
        }
    }

    if !strtab.is_empty() {
        let mut str_name = [b' '; 16];
        str_name[..2].copy_from_slice(b"//");
        write_header(&mut out, &str_name, strtab.len());
        out.extend_from_slice(&strtab);
        if !strtab.len().is_multiple_of(2) {
            out.push(b'\n');
        }
    }

    for (member, name_field) in members.iter().zip(&header_names) {
        write_header(&mut out, name_field, member.data.len());
        out.extend_from_slice(member.data);
        if !member.data.len().is_multiple_of(2) {
            out.push(b'\n');
        }
    }

    Ok(out)
}

fn parse_gnu<'a>(bytes: &'a [u8], out: &mut Vec<Member<'a>>) -> Result<()> {
    let mut pos = MAGIC.len();
    let mut strtab: Option<&'a [u8]> = None;
    let mut sym_by_offset: HashMap<usize, Vec<Vec<u8>>> = HashMap::new();
    let mut raw_members: Vec<(usize, [u8; 16], &'a [u8])> = Vec::new();
    let mut saw_first_slash = false;

    while pos < bytes.len() {
        if pos + HEADER_LEN > bytes.len() {
            return Err("truncated archive member header".into());
        }
        let header = &bytes[pos..pos + HEADER_LEN];
        if &header[58..60] != b"`\n" {
            return Err(format!("invalid archive header terminator at offset {pos}").into());
        }
        let mut name_field = [0u8; 16];
        name_field.copy_from_slice(&header[..16]);
        let size = parse_decimal(&header[48..58])?;
        let data_start = pos + HEADER_LEN;
        let data_end = data_start
            .checked_add(size)
            .ok_or("archive member size overflow")?;
        if data_end > bytes.len() {
            return Err("truncated archive member payload".into());
        }
        let data = &bytes[data_start..data_end];
        let trimmed = trim_end_spaces(&name_field);

        if trimmed == b"/" && !saw_first_slash {
            saw_first_slash = true;
            parse_gnu_symtab(data, 4, &mut sym_by_offset)?;
        } else if trimmed == b"/SYM64/" && !saw_first_slash {
            saw_first_slash = true;
            parse_gnu_symtab(data, 8, &mut sym_by_offset)?;
        } else if trimmed == b"/" && saw_first_slash {
            // COFF second linker member: ignored because the first member already
            // lists every symbol and member offset.
        } else if trimmed == b"/<ECSYMBOLS>/" {
            // COFF ARM64EC symbol table: not an object member.
        } else if trimmed == b"//" {
            strtab = Some(data);
        } else {
            raw_members.push((pos, name_field, data));
        }

        pos = data_end + (size & 1);
    }

    for (member_offset, name_field, data) in raw_members {
        let name = decode_gnu_name(&name_field, strtab)?;
        let symbols = sym_by_offset.remove(&member_offset).unwrap_or_default();
        out.push(Member {
            name,
            data,
            symbols,
        });
    }
    Ok(())
}

fn parse_gnu_symtab(
    data: &[u8],
    word: usize,
    by_offset: &mut HashMap<usize, Vec<Vec<u8>>>,
) -> Result<()> {
    if data.len() < word {
        return Ok(());
    }
    let count = read_be_word(&data[..word]);
    let offsets_end = word
        .checked_mul(count + 1)
        .ok_or("symbol table size overflow")?;
    if offsets_end > data.len() {
        return Err("truncated symbol table".into());
    }
    let names = &data[offsets_end..];
    let mut name_pos = 0;
    for i in 0..count {
        let member_offset = read_be_word(&data[word * (i + 1)..word * (i + 2)]);
        let nul = names[name_pos..]
            .iter()
            .position(|&b| b == 0)
            .ok_or("unterminated symbol name")?;
        let sym = names[name_pos..name_pos + nul].to_vec();
        name_pos += nul + 1;
        by_offset.entry(member_offset).or_default().push(sym);
    }
    Ok(())
}

fn read_be_word(slice: &[u8]) -> usize {
    slice
        .iter()
        .fold(0usize, |acc, &b| (acc << 8) | usize::from(b))
}

fn decode_gnu_name(field: &[u8; 16], strtab: Option<&[u8]>) -> Result<Vec<u8>> {
    let trimmed = trim_end_spaces(field);
    if let Some(rest) = trimmed.strip_prefix(b"/") {
        let offset = parse_decimal(rest)?;
        let table = strtab.ok_or("long filename without // string table")?;
        if offset >= table.len() {
            return Err("long filename offset out of range".into());
        }
        let slice = &table[offset..];
        let end = slice
            .iter()
            .position(|&b| b == b'\n' || b == 0)
            .unwrap_or(slice.len());
        let name = slice[..end].strip_suffix(b"/").unwrap_or(&slice[..end]);
        return Ok(name.to_vec());
    }
    let name = trimmed.strip_suffix(b"/").unwrap_or(trimmed);
    Ok(name.to_vec())
}

fn merge_coff<'a>(inputs: &'a [(std::path::PathBuf, Vec<u8>)]) -> Result<Vec<u8>> {
    let mut members: Vec<Member<'a>> = Vec::new();
    for (path, bytes) in inputs {
        parse_gnu(bytes, &mut members)
            .map_err(|e| format!("parsing COFF archive {}: {e}", path.display()))?;
    }
    if members.len() > u16::MAX as usize {
        return Err("merged COFF archive exceeds 16-bit member index range".into());
    }

    // COFF longnames table (`//`) uses NUL-terminated paths (no trailing `/\n`).
    let mut strtab: Vec<u8> = Vec::new();
    let mut header_names: Vec<[u8; 16]> = Vec::with_capacity(members.len());
    for member in &members {
        if member.name.len() <= 15
            && !member.name.contains(&b'/')
            && !member.name.contains(&b'\\')
            && !member.name.contains(&b' ')
        {
            let mut field = [b' '; 16];
            field[..member.name.len()].copy_from_slice(&member.name);
            field[member.name.len()] = b'/';
            header_names.push(field);
        } else {
            let offset = strtab.len();
            strtab.extend_from_slice(&member.name);
            strtab.push(0);
            let label = format!("/{offset}");
            let mut field = [b' '; 16];
            field[..label.len()].copy_from_slice(label.as_bytes());
            header_names.push(field);
        }
    }

    let mut sym_entries: Vec<(Vec<u8>, usize)> = Vec::new();
    for (idx, member) in members.iter().enumerate() {
        for sym in &member.symbols {
            sym_entries.push((sym.clone(), idx));
        }
    }
    let total_symbols = sym_entries.len();
    let symbol_names_bytes: usize = sym_entries.iter().map(|(s, _)| s.len() + 1).sum();

    // First linker member (`/`): big-endian symbol count, offsets, NUL names.
    let first_body_len = 4 + 4 * total_symbols + symbol_names_bytes;
    let first_total = HEADER_LEN + padded_len(first_body_len);

    // Second linker member (`/`): little-endian member count, member offsets,
    // symbol count, 1-based u16 member indices, and lexically sorted NUL names.
    let mut sorted_syms = sym_entries.clone();
    sorted_syms.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    let second_body_len = 4 + 4 * members.len() + 4 + 2 * total_symbols + symbol_names_bytes;
    let second_total = HEADER_LEN + padded_len(second_body_len);

    let strtab_total = if !strtab.is_empty() {
        HEADER_LEN + padded_len(strtab.len())
    } else {
        0
    };

    let mut offset = MAGIC.len() + first_total + second_total + strtab_total;
    let mut member_offsets = Vec::with_capacity(members.len());
    for member in &members {
        member_offsets.push(offset);
        offset += HEADER_LEN + padded_len(member.data.len());
    }
    if offset > u32::MAX as usize {
        return Err("merged COFF archive exceeds 32-bit symbol table range".into());
    }

    let mut out = Vec::with_capacity(offset);
    out.extend_from_slice(MAGIC);

    // First linker member.
    let mut sym_name = [b' '; 16];
    sym_name[0] = b'/';
    write_header(&mut out, &sym_name, first_body_len);
    out.extend_from_slice(&(total_symbols as u32).to_be_bytes());
    for (_, member_idx) in &sym_entries {
        out.extend_from_slice(&(member_offsets[*member_idx] as u32).to_be_bytes());
    }
    for (sym, _) in &sym_entries {
        out.extend_from_slice(sym);
        out.push(0);
    }
    if !first_body_len.is_multiple_of(2) {
        out.push(b'\n');
    }

    // Second linker member (required by MSVC `link.exe`).
    write_header(&mut out, &sym_name, second_body_len);
    out.extend_from_slice(&(members.len() as u32).to_le_bytes());
    for &member_offset in &member_offsets {
        out.extend_from_slice(&(member_offset as u32).to_le_bytes());
    }
    out.extend_from_slice(&(total_symbols as u32).to_le_bytes());
    for (_, member_idx) in &sorted_syms {
        out.extend_from_slice(&((*member_idx + 1) as u16).to_le_bytes());
    }
    for (sym, _) in &sorted_syms {
        out.extend_from_slice(sym);
        out.push(0);
    }
    if !second_body_len.is_multiple_of(2) {
        out.push(b'\n');
    }

    if !strtab.is_empty() {
        let mut str_name = [b' '; 16];
        str_name[..2].copy_from_slice(b"//");
        write_header(&mut out, &str_name, strtab.len());
        out.extend_from_slice(&strtab);
        if !strtab.len().is_multiple_of(2) {
            out.push(b'\n');
        }
    }

    for (member, name_field) in members.iter().zip(&header_names) {
        write_header(&mut out, name_field, member.data.len());
        out.extend_from_slice(member.data);
        if !member.data.len().is_multiple_of(2) {
            out.push(b'\n');
        }
    }

    Ok(out)
}

fn merge_bsd<'a>(inputs: &'a [(std::path::PathBuf, Vec<u8>)]) -> Result<Vec<u8>> {
    let mut members: Vec<Member<'a>> = Vec::new();
    for (path, bytes) in inputs {
        parse_bsd(bytes, &mut members)
            .map_err(|e| format!("parsing BSD archive {}: {e}", path.display()))?;
    }

    // Build sorted BSD `__.SYMDEF SORTED` symbol table, padded to 8 bytes so
    // Darwin 64-bit Mach-O members start on aligned boundaries.
    let mut sym_entries: Vec<(Vec<u8>, usize)> = Vec::new();
    for (idx, member) in members.iter().enumerate() {
        for sym in &member.symbols {
            sym_entries.push((sym.clone(), idx));
        }
    }
    sym_entries.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));

    let mut strtab: Vec<u8> = Vec::new();
    let mut str_offsets: Vec<u32> = Vec::with_capacity(sym_entries.len());
    for (sym, _) in &sym_entries {
        str_offsets.push(strtab.len() as u32);
        strtab.extend_from_slice(sym);
        strtab.push(0);
    }
    while !strtab.len().is_multiple_of(8) {
        strtab.push(0);
    }

    let symdef_name = b"__.SYMDEF SORTED\0\0\0\0"; // 20 bytes; 8 + 60 + 20 = 88 (8-byte aligned)
    let ranlib_bytes = sym_entries.len() * 8;
    let symdef_payload_len = symdef_name.len() + 4 + ranlib_bytes + 4 + strtab.len();
    let symdef_total = HEADER_LEN + padded_len(symdef_payload_len);

    // Encode every regular member with BSD `#1/<len>` NUL-padded so that each
    // Mach-O object payload starts at an 8-byte-aligned archive offset, as
    // required by Apple's arm64 `ld64` / `ld_prime`.
    struct Encoded<'a> {
        name_field: [u8; 16],
        ext_name: Vec<u8>,
        data: &'a [u8],
    }
    let mut encoded = Vec::with_capacity(members.len());
    let mut offset = MAGIC.len() + symdef_total;
    let mut member_offsets = Vec::with_capacity(members.len());
    for member in &members {
        member_offsets.push(offset);
        let mut ext = member.name.clone();
        ext.push(0);
        while !(offset + HEADER_LEN + ext.len()).is_multiple_of(8) {
            ext.push(0);
        }
        let label = format!("#1/{}", ext.len());
        let mut name_field = [b' '; 16];
        name_field[..label.len()].copy_from_slice(label.as_bytes());
        let body_len = ext.len() + member.data.len();
        offset += HEADER_LEN + padded_len(body_len);
        encoded.push(Encoded {
            name_field,
            ext_name: ext,
            data: member.data,
        });
    }
    if offset > u32::MAX as usize {
        return Err("merged BSD archive exceeds 32-bit symbol table range".into());
    }

    let mut out = Vec::with_capacity(offset);
    out.extend_from_slice(MAGIC);

    let mut symdef_field = [b' '; 16];
    let label = format!("#1/{}", symdef_name.len());
    symdef_field[..label.len()].copy_from_slice(label.as_bytes());
    write_header(&mut out, &symdef_field, symdef_payload_len);
    out.extend_from_slice(symdef_name);
    out.extend_from_slice(&(ranlib_bytes as u32).to_le_bytes());
    for ((_, member_idx), str_off) in sym_entries.iter().zip(str_offsets) {
        out.extend_from_slice(&str_off.to_le_bytes());
        out.extend_from_slice(&(member_offsets[*member_idx] as u32).to_le_bytes());
    }
    out.extend_from_slice(&(strtab.len() as u32).to_le_bytes());
    out.extend_from_slice(&strtab);
    if !symdef_payload_len.is_multiple_of(2) {
        out.push(b'\n');
    }

    for member in encoded {
        let body_len = member.ext_name.len() + member.data.len();
        write_header(&mut out, &member.name_field, body_len);
        out.extend_from_slice(&member.ext_name);
        out.extend_from_slice(member.data);
        if !body_len.is_multiple_of(2) {
            out.push(b'\n');
        }
    }

    Ok(out)
}

fn parse_bsd<'a>(bytes: &'a [u8], out: &mut Vec<Member<'a>>) -> Result<()> {
    let mut pos = MAGIC.len();
    let mut sym_by_offset: HashMap<usize, Vec<Vec<u8>>> = HashMap::new();
    let mut raw_members: Vec<(usize, Vec<u8>, &'a [u8])> = Vec::new();

    while pos < bytes.len() {
        if pos + HEADER_LEN > bytes.len() {
            return Err("truncated archive member header".into());
        }
        let header = &bytes[pos..pos + HEADER_LEN];
        if &header[58..60] != b"`\n" {
            return Err(format!("invalid archive header terminator at offset {pos}").into());
        }
        let size = parse_decimal(&header[48..58])?;
        let data_start = pos + HEADER_LEN;
        let data_end = data_start
            .checked_add(size)
            .ok_or("archive member size overflow")?;
        if data_end > bytes.len() {
            return Err("truncated archive member payload".into());
        }
        let raw_data = &bytes[data_start..data_end];
        let trimmed = trim_end_spaces(&header[..16]);
        let (name, data) = if let Some(rest) = trimmed.strip_prefix(b"#1/") {
            let ext_len = parse_decimal(rest)?;
            if ext_len > raw_data.len() {
                return Err("BSD extended filename exceeds member payload".into());
            }
            let raw_name = &raw_data[..ext_len];
            let end = raw_name
                .iter()
                .position(|&b| b == 0)
                .unwrap_or(raw_name.len());
            (raw_name[..end].to_vec(), &raw_data[ext_len..])
        } else {
            (trimmed.to_vec(), raw_data)
        };

        if name == b"__.SYMDEF" || name == b"__.SYMDEF SORTED" {
            parse_bsd_symtab(data, 4, &mut sym_by_offset)?;
        } else if name == b"__.SYMDEF_64" || name == b"__.SYMDEF_64 SORTED" {
            parse_bsd_symtab(data, 8, &mut sym_by_offset)?;
        } else {
            raw_members.push((pos, name, data));
        }

        pos = data_end + (size & 1);
    }

    for (member_offset, name, data) in raw_members {
        let symbols = sym_by_offset.remove(&member_offset).unwrap_or_default();
        out.push(Member {
            name,
            data,
            symbols,
        });
    }
    Ok(())
}

fn read_le_word(slice: &[u8]) -> usize {
    slice
        .iter()
        .rev()
        .fold(0usize, |acc, &b| (acc << 8) | usize::from(b))
}

fn parse_bsd_symtab(
    data: &[u8],
    word: usize,
    by_offset: &mut HashMap<usize, Vec<Vec<u8>>>,
) -> Result<()> {
    if data.len() < 2 * word {
        return Ok(());
    }
    let entry_size = 2 * word;
    let ranlib_bytes = read_le_word(&data[..word]);
    let strtab_len_pos = word
        .checked_add(ranlib_bytes)
        .ok_or("BSD symtab overflow")?;
    if !ranlib_bytes.is_multiple_of(entry_size) || strtab_len_pos + word > data.len() {
        return Err("truncated BSD symbol table".into());
    }
    let strtab_len = read_le_word(&data[strtab_len_pos..strtab_len_pos + word]);
    let strtab_start = strtab_len_pos + word;
    let strtab = data
        .get(strtab_start..strtab_start + strtab_len)
        .ok_or("truncated BSD symbol string table")?;
    let count = ranlib_bytes / entry_size;
    for i in 0..count {
        let base = word + i * entry_size;
        let strx = read_le_word(&data[base..base + word]);
        let member_offset = read_le_word(&data[base + word..base + entry_size]);
        if strx >= strtab.len() {
            return Err("BSD symbol string offset out of range".into());
        }
        let nul = strtab[strx..]
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(strtab.len() - strx);
        by_offset
            .entry(member_offset)
            .or_default()
            .push(strtab[strx..strx + nul].to_vec());
    }
    Ok(())
}

fn trim_end_spaces(bytes: &[u8]) -> &[u8] {
    let end = bytes
        .iter()
        .rposition(|&b| b != b' ')
        .map_or(0, |idx| idx + 1);
    &bytes[..end]
}

fn padded_len(len: usize) -> usize {
    len + (len & 1)
}

fn write_header(out: &mut Vec<u8>, name: &[u8; 16], size: usize) {
    let mut header = [b' '; HEADER_LEN];
    header[..16].copy_from_slice(name);
    header[16] = b'0'; // mtime
    header[28] = b'0'; // uid
    header[34] = b'0'; // gid
    header[40..46].copy_from_slice(b"100644"); // mode
    let size_str = size.to_string();
    header[48..48 + size_str.len()].copy_from_slice(size_str.as_bytes());
    header[58..60].copy_from_slice(b"`\n");
    out.extend_from_slice(&header);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn make_gnu(members: &[(&str, &[u8], &[&str])]) -> Vec<u8> {
        let mut parsed = Vec::new();
        for &(name, data, syms) in members {
            parsed.push(Member {
                name: name.as_bytes().to_vec(),
                data,
                symbols: syms.iter().map(|s| s.as_bytes().to_vec()).collect(),
            });
        }
        // Round-trip through merge_gnu by constructing one synthetic archive first.
        let mut out = MAGIC.to_vec();
        let mut strtab = Vec::new();
        let mut names = Vec::new();
        for m in &parsed {
            if m.name.len() <= 15 {
                let mut f = [b' '; 16];
                f[..m.name.len()].copy_from_slice(&m.name);
                f[m.name.len()] = b'/';
                names.push(f);
            } else {
                let off = strtab.len();
                strtab.extend_from_slice(&m.name);
                strtab.extend_from_slice(b"/\n");
                let l = format!("/{off}");
                let mut f = [b' '; 16];
                f[..l.len()].copy_from_slice(l.as_bytes());
                names.push(f);
            }
        }
        let total_syms: usize = parsed.iter().map(|m| m.symbols.len()).sum();
        let sym_str_len: usize = parsed
            .iter()
            .flat_map(|m| m.symbols.iter())
            .map(|s| s.len() + 1)
            .sum();
        let sym_body = if total_syms > 0 {
            4 + 4 * total_syms + sym_str_len
        } else {
            0
        };
        let mut offset = MAGIC.len()
            + if total_syms > 0 {
                HEADER_LEN + padded_len(sym_body)
            } else {
                0
            }
            + if !strtab.is_empty() {
                HEADER_LEN + padded_len(strtab.len())
            } else {
                0
            };
        let mut offs = Vec::new();
        for m in &parsed {
            offs.push(offset);
            offset += HEADER_LEN + padded_len(m.data.len());
        }
        if total_syms > 0 {
            let mut f = [b' '; 16];
            f[0] = b'/';
            write_header(&mut out, &f, sym_body);
            out.extend_from_slice(&(total_syms as u32).to_be_bytes());
            for (m, &o) in parsed.iter().zip(&offs) {
                for _ in &m.symbols {
                    out.extend_from_slice(&(o as u32).to_be_bytes());
                }
            }
            for m in &parsed {
                for s in &m.symbols {
                    out.extend_from_slice(s);
                    out.push(0);
                }
            }
            if !sym_body.is_multiple_of(2) {
                out.push(b'\n');
            }
        }
        if !strtab.is_empty() {
            let mut f = [b' '; 16];
            f[..2].copy_from_slice(b"//");
            write_header(&mut out, &f, strtab.len());
            out.extend_from_slice(&strtab);
            if !strtab.len().is_multiple_of(2) {
                out.push(b'\n');
            }
        }
        for (m, f) in parsed.iter().zip(&names) {
            write_header(&mut out, f, m.data.len());
            out.extend_from_slice(m.data);
            if !m.data.len().is_multiple_of(2) {
                out.push(b'\n');
            }
        }
        out
    }

    #[test]
    fn merges_gnu_archives_preserving_long_names_and_symbols() {
        let a = make_gnu(&[
            ("short.o", b"abc", &["sym_a", "sym_b"]),
            (
                "very_long_object_member_name_one.o",
                b"1234",
                &["sym_long_1"],
            ),
        ]);
        let b = make_gnu(&[
            ("odd.o", b"xyz", &["sym_c"]),
            (
                "very_long_object_member_name_two.o",
                b"56789",
                &["sym_long_2"],
            ),
        ]);
        let merged = merge_bytes(&[(PathBuf::from("a.a"), a), (PathBuf::from("b.a"), b)]).unwrap();
        let archive = object::read::archive::ArchiveFile::parse(&*merged).unwrap();
        let mut names = Vec::new();
        for member in archive.members() {
            let member = member.unwrap();
            names.push(String::from_utf8_lossy(member.name()).into_owned());
        }
        assert_eq!(
            names,
            vec![
                "short.o",
                "very_long_object_member_name_one.o",
                "odd.o",
                "very_long_object_member_name_two.o",
            ]
        );
        let syms: Vec<_> = archive
            .symbols()
            .unwrap()
            .unwrap()
            .map(|s| {
                let s = s.unwrap();
                let member = archive.member(s.offset()).unwrap();
                (
                    String::from_utf8_lossy(s.name()).into_owned(),
                    String::from_utf8_lossy(member.name()).into_owned(),
                )
            })
            .collect();
        assert_eq!(
            syms,
            vec![
                ("sym_a".into(), "short.o".into()),
                ("sym_b".into(), "short.o".into()),
                (
                    "sym_long_1".into(),
                    "very_long_object_member_name_one.o".into()
                ),
                ("sym_c".into(), "odd.o".into()),
                (
                    "sym_long_2".into(),
                    "very_long_object_member_name_two.o".into()
                ),
            ]
        );
    }

    #[test]
    fn merges_bsd_archives_preserving_sorted_symdef_and_8_byte_alignment() {
        let mut inputs = Vec::new();
        let first = merge_bsd(&[]).unwrap();
        assert!(first.starts_with(MAGIC));
        // Build one 32-bit BSD archive and one 64-bit BSD archive with odd-sized
        // payloads and both short and long names.
        let bsd_a = {
            let mut out = MAGIC.to_vec();
            let sym_name = b"__.SYMDEF SORTED\0\0\0\0";
            let strtab = b"_alpha\0\0";
            let payload_len = sym_name.len() + 4 + 8 + 4 + strtab.len();
            let member_off = MAGIC.len() + HEADER_LEN + padded_len(payload_len);
            let mut f = [b' '; 16];
            f[..5].copy_from_slice(b"#1/20");
            write_header(&mut out, &f, payload_len);
            out.extend_from_slice(sym_name);
            out.extend_from_slice(&8u32.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&(member_off as u32).to_le_bytes());
            out.extend_from_slice(&(strtab.len() as u32).to_le_bytes());
            out.extend_from_slice(strtab);
            let mut mf = [b' '; 16];
            mf[..3].copy_from_slice(b"a.o");
            write_header(&mut out, &mf, 3);
            out.extend_from_slice(b"aaa\n");
            out
        };
        let bsd_b = {
            let mut out = MAGIC.to_vec();
            let sym_name = b"__.SYMDEF_64 SORTED\0";
            let strtab = b"_beta\0\0\0";
            let payload_len = sym_name.len() + 8 + 16 + 8 + strtab.len();
            let member_off = MAGIC.len() + HEADER_LEN + padded_len(payload_len);
            let mut f = [b' '; 16];
            f[..5].copy_from_slice(b"#1/20");
            write_header(&mut out, &f, payload_len);
            out.extend_from_slice(sym_name);
            out.extend_from_slice(&16u64.to_le_bytes());
            out.extend_from_slice(&0u64.to_le_bytes());
            out.extend_from_slice(&(member_off as u64).to_le_bytes());
            out.extend_from_slice(&(strtab.len() as u64).to_le_bytes());
            out.extend_from_slice(strtab);
            let long_name = b"very_long_macos_member_name.o\0\0\0";
            let mut mf = [b' '; 16];
            mf[..5].copy_from_slice(b"#1/32");
            write_header(&mut out, &mf, long_name.len() + 5);
            out.extend_from_slice(long_name);
            out.extend_from_slice(b"bbbbb\n");
            out
        };
        inputs.push((PathBuf::from("a.a"), bsd_a));
        inputs.push((PathBuf::from("b.a"), bsd_b));
        let merged = merge_bytes(&inputs).unwrap();
        let archive = object::read::archive::ArchiveFile::parse(&*merged).unwrap();
        assert_eq!(archive.kind(), object::read::archive::ArchiveKind::Bsd);
        let mut members = Vec::new();
        for member in archive.members() {
            let member = member.unwrap();
            let (data_offset, _) = member.file_range();
            assert_eq!(
                data_offset % 8,
                0,
                "BSD member {:?} payload at offset {data_offset} is not 8-byte aligned",
                String::from_utf8_lossy(member.name())
            );
            members.push((
                String::from_utf8_lossy(member.name()).into_owned(),
                member.data(&*merged).unwrap().to_vec(),
            ));
        }
        assert_eq!(
            members,
            vec![
                ("a.o".into(), b"aaa".to_vec()),
                ("very_long_macos_member_name.o".into(), b"bbbbb".to_vec()),
            ]
        );
        let syms: Vec<_> = archive
            .symbols()
            .unwrap()
            .unwrap()
            .map(|s| {
                let s = s.unwrap();
                let member = archive.member(s.offset()).unwrap();
                (
                    String::from_utf8_lossy(s.name()).into_owned(),
                    String::from_utf8_lossy(member.name()).into_owned(),
                )
            })
            .collect();
        assert_eq!(
            syms,
            vec![
                ("_alpha".into(), "a.o".into()),
                ("_beta".into(), "very_long_macos_member_name.o".into()),
            ]
        );
    }

    #[test]
    fn merges_coff_archives_preserving_second_linker_member_and_nul_longnames() {
        let make_coff = |members: &[(&str, &[u8], &[&str])]| -> Vec<u8> {
            let mut out = MAGIC.to_vec();
            let mut strtab = Vec::new();
            let mut names = Vec::new();
            for &(name, _, _) in members {
                if name.len() <= 15
                    && !name.contains('/')
                    && !name.contains('\\')
                    && !name.contains(' ')
                {
                    let mut f = [b' '; 16];
                    f[..name.len()].copy_from_slice(name.as_bytes());
                    f[name.len()] = b'/';
                    names.push(f);
                } else {
                    let off = strtab.len();
                    strtab.extend_from_slice(name.as_bytes());
                    strtab.push(0);
                    let l = format!("/{off}");
                    let mut f = [b' '; 16];
                    f[..l.len()].copy_from_slice(l.as_bytes());
                    names.push(f);
                }
            }
            let mut syms = Vec::new();
            for (idx, &(_, _, member_syms)) in members.iter().enumerate() {
                for &s in member_syms {
                    syms.push((s.as_bytes().to_vec(), idx));
                }
            }
            let str_bytes: usize = syms.iter().map(|(s, _)| s.len() + 1).sum();
            let first_body = 4 + 4 * syms.len() + str_bytes;
            let second_body = 4 + 4 * members.len() + 4 + 2 * syms.len() + str_bytes;
            let mut sorted = syms.clone();
            sorted.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
            let mut offset = MAGIC.len()
                + HEADER_LEN
                + padded_len(first_body)
                + HEADER_LEN
                + padded_len(second_body)
                + if strtab.is_empty() {
                    0
                } else {
                    HEADER_LEN + padded_len(strtab.len())
                };
            let mut offs = Vec::new();
            for &(_, data, _) in members {
                offs.push(offset);
                offset += HEADER_LEN + padded_len(data.len());
            }
            let mut slash = [b' '; 16];
            slash[0] = b'/';
            write_header(&mut out, &slash, first_body);
            out.extend_from_slice(&(syms.len() as u32).to_be_bytes());
            for (_, idx) in &syms {
                out.extend_from_slice(&(offs[*idx] as u32).to_be_bytes());
            }
            for (s, _) in &syms {
                out.extend_from_slice(s);
                out.push(0);
            }
            if !first_body.is_multiple_of(2) {
                out.push(b'\n');
            }
            write_header(&mut out, &slash, second_body);
            out.extend_from_slice(&(members.len() as u32).to_le_bytes());
            for &o in &offs {
                out.extend_from_slice(&(o as u32).to_le_bytes());
            }
            out.extend_from_slice(&(sorted.len() as u32).to_le_bytes());
            for (_, idx) in &sorted {
                out.extend_from_slice(&((*idx + 1) as u16).to_le_bytes());
            }
            for (s, _) in &sorted {
                out.extend_from_slice(s);
                out.push(0);
            }
            if !second_body.is_multiple_of(2) {
                out.push(b'\n');
            }
            if !strtab.is_empty() {
                let mut dbl = [b' '; 16];
                dbl[..2].copy_from_slice(b"//");
                write_header(&mut out, &dbl, strtab.len());
                out.extend_from_slice(&strtab);
                if !strtab.len().is_multiple_of(2) {
                    out.push(b'\n');
                }
            }
            for ((_, data, _), f) in members.iter().zip(&names) {
                write_header(&mut out, f, data.len());
                out.extend_from_slice(data);
                if !data.len().is_multiple_of(2) {
                    out.push(b'\n');
                }
            }
            out
        };

        let a = make_coff(&[
            ("short.obj", b"obj1", &["z_sym", "a_sym"]),
            (
                "dir\\very_long_sqlite3_object.obj",
                b"obj2!",
                &["sqlite3_open"],
            ),
        ]);
        let b = make_coff(&[("brotli.obj", b"obj3", &["BrotliDecoderDecompress"])]);
        let merged = merge_bytes(&[
            (PathBuf::from("runtime.a"), a),
            (PathBuf::from("brotli.lib"), b),
        ])
        .unwrap();
        let archive = object::read::archive::ArchiveFile::parse(&*merged).unwrap();
        assert_eq!(archive.kind(), object::read::archive::ArchiveKind::Coff);
        let names: Vec<_> = archive
            .members()
            .map(|m| String::from_utf8_lossy(m.unwrap().name()).into_owned())
            .collect();
        assert_eq!(
            names,
            vec![
                "short.obj",
                "dir\\very_long_sqlite3_object.obj",
                "brotli.obj",
            ]
        );
        let syms: Vec<_> = archive
            .symbols()
            .unwrap()
            .unwrap()
            .map(|s| {
                let s = s.unwrap();
                let member = archive.member(s.offset()).unwrap();
                (
                    String::from_utf8_lossy(s.name()).into_owned(),
                    String::from_utf8_lossy(member.name()).into_owned(),
                )
            })
            .collect();
        assert_eq!(
            syms,
            vec![
                ("BrotliDecoderDecompress".into(), "brotli.obj".into()),
                ("a_sym".into(), "short.obj".into()),
                (
                    "sqlite3_open".into(),
                    "dir\\very_long_sqlite3_object.obj".into()
                ),
                ("z_sym".into(), "short.obj".into()),
            ]
        );
    }
}
