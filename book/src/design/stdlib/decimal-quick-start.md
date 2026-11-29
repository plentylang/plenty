# Quick start with decimals

Suppose you weigh a parcel, add the packaging, and divide the bill among three
customers. The measurements arrive as decimal text, the price is in cents,
and the final payments must add up to the bill.

## Read a measurement and keep its scale

Parse a decimal directly from the original text. The trailing zero in
`"1.20"` records that the weight was given to two decimal places. Addition
keeps the larger of the input scales. To check a recorded total, use
`compare` so that a difference in scale does not change the answer.

```plenty
import std.decimal as decimal
from std.fmt import FormatError

def main() -> Result[(), ParseError | FormatError | IoError]:
    parcel = decimal.parse("1.20")?
    packaging = decimal.parse("0.3")?
    weight = parcel + packaging
    print(weight)?
    recorded = decimal.parse("1.5")?
    if weight.compare(&recorded) == decimal.Order.Equal:
        print("Weights agree")?
    Ok(())
```

```output
1.50
Weights agree
```

The `?` on `parse` propagates invalid or out-of-range input. If the source
already holds a binary float, `from_f64` rounds that binary value to a scale
you choose. Parsing the original text keeps the digits the customer supplied.

## Decide when to round a charge

Write a price known in source as `2.15d`. For a price supplied in integer
cents, `decimal.of(cents, 2)` uses the same scale.
At that price per kilogram, a 1.50 kg parcel costs exactly 3.2250. Suppose
the billing policy rounds ties to the nearest even cent. Use
`quantize_with_status` to detect a change, and keep the exact charge to
measure it.

```plenty
import std.decimal as decimal
from std.decimal import Rounding
from std.fmt import FormatError

def main() -> Result[(), ParseError | IoError | AllocError | FormatError]:
    weight = decimal.parse("1.50")?
    price_per_kg = 2.15d
    charge = weight * price_per_kg
    bill = charge.quantize_with_status(2, Rounding.HalfEven)
    print(f"Calculated {charge}, billed {bill.value:.2f}"?)?
    if bill.inexact:
        unbilled = charge - bill.value
        print(f"Calculated minus billed: {unbilled}"?)?
    Ok(())
```

```output
Calculated 3.2250, billed 3.22
Calculated minus billed: 0.0050
```

The positive difference means the customer pays half a cent less than the
exact charge. Here 3.22 and 3.23 are equally close, and 3.22 has an even
last digit. With `Rounding.HalfAwayFromZero` the bill would be 3.23 and
`charge - bill.value` would be −0.0050. The choice belongs
to the operation. The `.2f` format controls only the printed text. When
only the rounded product is needed, `weight.mul_quantize(&price_per_kg, 2,
Rounding.HalfEven)` rounds once even if the exact product needs more than
38 coefficient digits.

## Divide a bill and account for every cent

Use `div` for a rounded quotient. Give it a nonzero divisor, the number of
fractional places, and a rounding mode. Use `allocate` for payments that
must sum to the bill. It distributes leftover cents in order.

```plenty
import std.decimal as decimal
from std.decimal import Rounding
from std.fmt import FormatError

def main() -> Result[(), AllocError | FormatError | IoError]:
    bill = 3.22d
    customers = decimal.nonzero_int(3)
    print(bill.div(&customers, 2, Rounding.HalfEven))?
    for payment in &bill.allocate(3)?:
        print(payment)?
    Ok(())
```

```output
1.07
1.08
1.07
1.07
```

Three payments of 1.07 would leave one cent unpaid. Giving that cent to the
first customer brings the total to 3.22.

Plenty decimals hold up to 38 coefficient digits at scales from 0 to 38.
When an arithmetic result may exceed that range, a [`checked:` block](../language/03-types/numbers.md#checked-blocks)
lets the caller handle overflow. See the [decimal reference](decimal.md) for
the rounding modes and conversion rules, or [calculate an invoice with tax](../../tutorial/07-modules/decimal-amounts.md).
