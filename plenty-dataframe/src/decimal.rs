//! Decimal128 transfers use two base-10^19 words and a null/sign tag.
use super::*;

const WORD_BASE: u64 = 10_000_000_000_000_000_000;

fn schema(message: &str) -> NativeError {
    NativeError::new(1, message)
}

fn decimal_shape(precision: i64, scale: i64) -> Result<(usize, usize)> {
    if !(1..=38).contains(&precision) || !(0..=precision).contains(&scale) {
        return Err(schema(
            "decimal columns require 1 <= precision <= 38 and 0 <= scale <= precision",
        ));
    }
    Ok((precision as usize, scale as usize))
}

fn coefficient(high: u64, low: u64, tag: u8) -> Result<Option<i128>> {
    if high >= WORD_BASE || low >= WORD_BASE {
        return Err(schema("invalid decimal coefficient word"));
    }
    let magnitude = i128::from(high) * i128::from(WORD_BASE) + i128::from(low);
    match tag {
        0 => Ok(None),
        1 => Ok(Some(magnitude)),
        2 => Ok(Some(-magnitude)),
        _ => Err(schema("invalid decimal sign or null tag")),
    }
}

fn words(value: Option<i128>) -> (u64, u64, u8) {
    let Some(value) = value else {
        return (0, 0, 0);
    };
    let magnitude = value.unsigned_abs();
    let base = u128::from(WORD_BASE);
    (
        (magnitude / base) as u64,
        (magnitude % base) as u64,
        if value < 0 { 2 } else { 1 },
    )
}

fn decimal_at<'a>(frame: &'a DataFrame, name: &str) -> Result<&'a DecimalChunked> {
    let column = frame.column(name)?;
    let values = column
        .decimal()
        .map_err(|_| schema("column is not Decimal"))?;
    decimal_shape(values.precision() as i64, values.scale() as i64)?;
    Ok(values)
}

fn fits_precision(value: i128, precision: usize) -> bool {
    value.unsigned_abs() < 10u128.pow(precision as u32)
}

export!(pldf_v1_decimal(name: *const u8, name_len: usize, precision: i64, scale: i64,
    data: *const u8, len: usize, stride: usize, tags: *const u8, tag_len: usize, tag_stride: usize,
    out: *mut *mut Column) {
    let (precision, scale) = decimal_shape(precision, scale)?;
    if tag_len.checked_mul(2) != Some(len) || tag_len > u32::MAX as usize {
        return Err(schema("decimal word and tag lengths do not match"));
    }
    check_view::<u64>(data, len, stride)?;
    check_view::<u8>(tags, tag_len, tag_stride)?;
    let mut coefficients = PrimitiveChunkedBuilder::<Int128Type>::new(text(name, name_len)?.into(), tag_len);
    for index in 0..tag_len {
        let high = data.add(2 * index * stride).cast::<u64>().read_unaligned();
        let low = data.add((2 * index + 1) * stride).cast::<u64>().read_unaligned();
        let tag = tags.add(index * tag_stride).read();
        let value = coefficient(high, low, tag)?;
        if value.is_some_and(|value| !fits_precision(value, precision)) {
            return Err(schema("decimal coefficient exceeds column precision"));
        }
        coefficients.append_option(value);
    }
    let series = coefficients.finish()
        .into_decimal_unchecked(precision, scale)
        .into_series();
    put(out, series.into())
});

export!(pldf_v1_get_decimal(frame: *const DataFrame, name: *const u8, name_len: usize, row: i64,
    high: *mut u64, low: *mut u64, tag: *mut u8, scale: *mut i64) {
    let frame = get(frame)?;
    let row = columns::checked_row(frame, row)?;
    let values = decimal_at(frame, text(name, name_len)?)?;
    let value = values.physical().get(row);
    if value.is_some_and(|value| !fits_precision(value, values.precision())) {
        return Err(schema("decimal coefficient exceeds column precision"));
    }
    if high.is_null() || low.is_null() || tag.is_null() || scale.is_null() {
        return Err(schema("null decimal scalar output"));
    }
    (*high, *low, *tag) = words(value);
    *scale = values.scale() as i64;
    Ok(())
});

export!(pldf_v1_values_decimal(frame: *const DataFrame, name: *const u8, name_len: usize, nullable: u8,
    data: *mut u8, len: usize, stride: usize, tags: *mut u8, tag_len: usize, tag_stride: usize,
    scale: *mut i64) {
    let values = decimal_at(get(frame)?, text(name, name_len)?)?;
    if scale.is_null() || !matches!(nullable, 0 | 1) || tag_len != values.len() || tag_len.checked_mul(2) != Some(len) {
        return Err(schema("decimal output buffer lengths do not match column"));
    }
    if nullable == 0 && values.null_count() != 0 {
        return Err(NativeError::new(5, "column contains nulls; use nullable decimal extraction"));
    }
    check_view::<u64>(data, len, stride)?;
    check_view::<u8>(tags, tag_len, tag_stride)?;
    let physical = values.physical();
    if physical.iter().flatten().any(|value| !fits_precision(value, values.precision())) {
        return Err(schema("decimal coefficient exceeds column precision"));
    }
    for (index, value) in physical.iter().enumerate() {
        let (high, low, tag) = words(value);
        data.add(2 * index * stride).cast::<u64>().write_unaligned(high);
        data.add((2 * index + 1) * stride).cast::<u64>().write_unaligned(low);
        tags.add(index * tag_stride).write(tag);
    }
    *scale = values.scale() as i64;
    Ok(())
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_precision_error_leaves_column_unpublished() {
        let words = [0u64, 0, 0, 99, 0, 100];
        let tags = [0u8, 2, 1];
        let mut out = ptr::null_mut();
        // SAFETY: both inputs cover the specified views and out is a writable null slot.
        let error = unsafe {
            pldf_v1_decimal(
                b"d".as_ptr(),
                1,
                2,
                1,
                words.as_ptr().cast(),
                words.len(),
                size_of::<u64>(),
                tags.as_ptr(),
                tags.len(),
                1,
                &mut out,
            )
        };
        assert!(out.is_null());
        assert!(!error.is_null());
        // SAFETY: the failing call returned a uniquely owned native error.
        let error = unsafe { Box::from_raw(error) };
        assert_eq!(error.kind, 1);
        assert_eq!(
            error.message,
            "decimal coefficient exceeds column precision"
        );
    }
}
