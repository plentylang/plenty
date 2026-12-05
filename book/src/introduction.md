<header class="book-intro-banner">
    <p>The Plenty programming language</p>
</header>

# Introduction

Plenty is a statically typed, general-purpose language that compiles ahead of
time to native code. Its syntax draws on Python, its ownership rules on Rust,
and its treatment of allocation failure on Zig.

[Learn Plenty](tutorial/index.md) walks you through building a command-line
tool. Use the [Reference](design/index.md) to look up language rules, library
operations, and compiler behavior.

## Why the name "Plenty"?

I wanted a language that was easy to learn, read, and write, produced fast,
reliable programs, and shipped enough libraries for most everyday work.
The name comes from that idea of a programmer’s “land of plenty.”

## Getting Started

Start with [Setting up](tutorial/00-setting-up.md), then
[run your first program](tutorial/01-first-program/run-a-program.md).

## Tested examples

`cargo test --test integration test_tutorial::` checks tutorial examples
against their published output or expected diagnostics.
