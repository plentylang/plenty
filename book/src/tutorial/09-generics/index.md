# Generic code and protocols

Use type parameters when several types need the same algorithm or data shape.
These lessons build on core functions, borrowing, classes, and enums. Recursive
data is an optional extension at the end.

- [Replace duplicated functions with a type parameter](generic-functions.md)
- [Infer or choose a specialization](inference-and-specialization.md)
- [Requiring methods with a protocol](protocols.md)
- [Parameterize a class](generic-classes.md)
- [Parameterize an enum](generic-enums.md)
- [Parameterize a protocol](generic-protocols.md)
- [Use associated types in generic code](associated-types.md)
- [Grow any kind of list, set or dictionary](growth-protocols.md)
- [Store different implementations of a protocol](boxed-protocols.md)
- [Give a method its own type parameters](generic-methods.md)
- [Keep a numeric bound in the type](value-parameters.md)
- [Calculate with quantities](dimensions.md)
- [Build recursive data](recursive-data.md)
- [Use values through a box](recursive-boxes.md)
- [Store recursive children in a list](recursive-trees.md)
- [Remove a child and clean up a recursive structure](recursive-cleanup.md)
- [Traverse recursive data through a borrow](recursive-traversal.md)
- [Reborrow while following a recursive structure](recursive-borrowing.md)
- [Preserve a chain when insertion fails](recursive-insertion.md)
- [Represent parent links with node IDs](arena-trees.md)
