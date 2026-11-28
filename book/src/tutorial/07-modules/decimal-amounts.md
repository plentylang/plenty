# Calculate exact decimal amounts

Use `std.decimal` for amounts that need exact decimal arithmetic. Build the
price from integer cents and parse the tax rate from decimal text. Round
the tax once, at the point where the invoice requires cents.

```plenty
import std.decimal as decimal
from std.decimal import Rounding
from std.fmt import FormatError

def main() -> Result[(), ParseError | AllocError | FormatError | IoError]:
    price = decimal.of(1999, 2)
    subtotal = price * decimal.from_int(3)
    rate = decimal.parse("0.0825")?
    tax = subtotal.mul_quantize(&rate, 2, Rounding.HalfEven)
    total = subtotal + tax
    print(f"Total {total:.2f}"?)?

    for share in &total.allocate(5)?:
        print(share)?
    Ok(())
```

```output
Total 64.92
12.99
12.99
12.98
12.98
12.98
```

The format spec prints two fractional places. The tax was rounded in the
calculation so the total and the split both use cents. Splitting it five ways gives
two shares an extra cent so the shares add up to the original total.
`allocate` owns and returns a list, so `?` propagates a failed allocation.

Use `price.compare(&other) == decimal.Order.Equal` to test numeric equality
even when the prices have different scales. See the [decimal reference](../../design/stdlib/decimal.md)
for rounding modes, division and handling overflow with `checked:`.
