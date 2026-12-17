//! Read an owned field without borrowing SQLite memory across allocator calls.
use super::*;

fn base64(input: &[u8], mut emit: impl FnMut(&[u8])) -> Result<usize, i64> {
    if !input.len().is_multiple_of(4) {
        return Err(-13);
    }
    let mut size = 0;
    for (i, group) in input.as_chunks::<4>().0.iter().enumerate() {
        let last = (i + 1) * 4 == input.len();
        let len = if last && group[3] == b'=' {
            if group[2] == b'=' { 2 } else { 3 }
        } else {
            4
        };
        let mut v = [0u8; 4];
        for (j, &ch) in group[..len].iter().enumerate() {
            let error = (4 * i + j) as i64 * 4;
            v[j] = match ch {
                b'A'..=b'Z' => ch - b'A',
                b'a'..=b'z' => ch - b'a' + 26,
                b'0'..=b'9' => ch - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                b'=' => return Err(error + 1),
                _ => return Err(error),
            };
        }
        if len == 2 && v[1] & 15 != 0 || len == 3 && v[2] & 3 != 0 {
            return Err((4 * i + len - 1) as i64 * 4 + 2);
        }
        let bytes = [
            v[0] << 2 | v[1] >> 4,
            v[1] << 4 | v[2] >> 2,
            v[2] << 6 | v[3],
        ];
        emit(&bytes[..len - 1]);
        size += len - 1;
    }
    Ok(size)
}

unsafe fn read(
    stmt: *mut Stmt,
    col: c_int,
    bytes: bool,
    pool: Option<&Allocator>,
) -> Result<u128, i64> {
    unsafe {
        let kind = sqlite3_column_type(stmt, col);
        if bytes && kind == 4 {
            return column_blob_in(stmt, col, pool).map_err(|e| match e {
                AllocError::CapacityOverflow => -10,
                AllocError::OutOfMemory => -7,
            });
        }
        if kind != 3 {
            return Err(-20 - i64::from(kind));
        }
        let sql = |code: i64| if code == INVALID_UTF8 { code } else { -7 };
        if !bytes {
            return column_text_in(stmt, TextSource::Value(col), pool)
                .map(|p| p as u128)
                .map_err(|code| if code == -10 { code } else { sql(code) });
        }
        let size = with_column_text(stmt, TextSource::Value(col), |s| {
            base64(s.as_bytes(), |_| {})
        })
        .map_err(sql)??;
        let owner = match pool {
            Some(p) => byte_storage::create_in(p, size),
            None => byte_storage::create(size),
        }
        .map_err(|e| match e {
            AllocError::CapacityOverflow => -12,
            AllocError::OutOfMemory => -11,
        })?;
        let fill = with_column_text(stmt, TextSource::Value(col), |s| {
            base64(s.as_bytes(), |chunk| (*owner).extend_reserved(chunk))
        })
        .map_err(sql)
        .and_then(|r| r);
        if let Err(e) = fill {
            plenty_release(owner.cast());
            return Err(e);
        }
        Ok(owner as u128)
    }
}

pub(super) unsafe fn field(a: u128, b: u128, c: u128, bytes: bool) -> u128 {
    unsafe {
        let list = &*(a as *const super::super::Collection);
        let stmt = statement(b);
        match read(stmt, column(stmt, c), bytes, list.entries.allocator()) {
            Ok(value) => wrap(value, 0),
            Err(code) => wrap(code as u64 as u128, 1),
        }
    }
}
