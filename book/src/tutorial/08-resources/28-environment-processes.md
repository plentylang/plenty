# Read the environment and run other programs

`std.env` reads the variables a program was started with. `std.process` starts
another program from a list of arguments and collects what it prints:

```plenty
import std.bytes

import std.io

import std.env
import std.process
from std.process import Stdio

def main() -> Result[(), AllocError | IoError | std.bytes.BytesError | std.io.StreamError]:
    print(std.env.get("PLENTY_LESSON_UNSET")?)?
    mut command = std.process.command("printf")?
    command.arg("%s\n")?
    command.arg("two words; echo $HOME | wc")?
    command.stdout(Stdio.Piped)
    mut child = command.spawn()?
    output = child.output(4096)?
    print(output.stdout.to_text()?)?
    print(output.status.success(), output.status.code())?
    Ok(())
```
```output
Option[str].Nothing
two words; echo $HOME | wc

True Option[i32].Some(0)
```

An unset variable is `Nothing`, not an error. Each `arg` is one argument,
delivered byte for byte: the semicolon, the `$HOME`, and the `|` are printed,
not run, because no shell reads them. `Stdio.Piped` connects the child's output
to a pipe, and `output` collects at most 4096 bytes of it and waits for the
child to end.

If a configuration supplies arguments as one string, use `std.shlex.split`
to recognize quoted words, then pass them individually to `arg`. Do not quote
arguments passed to `arg` itself; those quotes would become literal data.

```plenty
import std.shlex
from std.shlex import ShlexError

def main() -> Result[(), ShlexError | AllocError | IoError]:
    arguments = std.shlex.split("--title 'Two words' --literal '$HOME'")?
    for argument in &arguments:
        print(argument)?
    Ok(())
```
```output
--title
Two words
--literal
$HOME
```

`split` removes word quoting without expanding `$HOME` or interpreting pipes.
To budget argument parsing with an allocator `out`, use
`std.shlex.split_in(&out, &line)?`. Allow room for the current word’s
pieces as well as the completed arguments.

When writing one argument into a POSIX shell command string, use
[`std.shlex.quote`](../../design/stdlib/shlex.md). Its
`std.shlex.quote_in(&out, &argument)?` form uses `out` for both escaping
and the result.

To find where to keep settings or caches, ask
[`std.fs.dirs`](../../design/stdlib/fs/dirs.md) rather than reading `HOME`
yourself: `config_dir()` and `cache_dir()` apply the XDG rules and return a
`Path`, or `Nothing` when the environment names no directory.

When shell syntax is what you want, ask for it by name. `shell` runs
`/bin/sh -c` with your script. `communicate` also feeds the child's input:

```plenty
import std.io

import std.bytes
import std.process
from std.process import Stdio

def main() -> Result[(), AllocError | IoError | std.io.StreamError | std.bytes.BytesError]:
    mut command = std.process.shell("tr a-z A-Z; echo \"mode: $MODE\" >&2; exit 3")?
    command.env("MODE", "loud")?
    command.stdin(Stdio.Piped)
    command.stdout(Stdio.Piped)
    command.stderr(Stdio.Piped)
    mut child = command.spawn()?
    output = child.communicate(b"quiet words", 4096)?
    print(output.stdout.to_text()?)?
    print(output.stderr.to_text()?)?
    print(output.status.success(), output.status.code())?
    Ok(())
```
```output
QUIET WORDS
mode: loud

False Option[i32].Some(3)
```

`env` sets a variable for this child only. `communicate` writes the input,
reads both outputs as they arrive so that no pipe fills up, and returns the
exit status. A nonzero exit code is a normal result: the program ran.
Output is bytes, and `to_text` fails with `InvalidUtf8` when a program writes
something that is not UTF-8. When you only need to show or log it, use
`to_text_lossy()`, which replaces invalid sequences with U+FFFD. Never
put text you did not write into a `shell` script; pass it as an argument or a
variable.

To keep a child's output in a log, give the stream a file. The file's open
mode decides what happens to earlier content: `"a"` appends, `"w"` truncates.
`stderr_to_stdout` sends both streams to the same place:

```plenty
import std.process
from std.process import Stdio

def main() -> Result[(), AllocError | IoError]:
    mut job = std.process.shell("echo started; echo warning >&2")?
    job.stdout(Stdio.File(open("job.log", "a")?))
    job.stderr_to_stdout()
    for _ in range(2):
        mut child = job.spawn()?
        print(child.wait()?.success())?
    with open("job.log")? as log:
        print(log.read()?)?
    Ok(())
```
```output
True
True
started
warning
started
warning

```

The command owns the file and hands each child a copy of it, so both runs
append to the same log. See
[redirecting a stream](../../design/stdlib/process.md#building-a-command) for
the access each stream needs.

A program that cannot be started is an error, and a child that runs too long
can be stopped:

```plenty
import std.time
import std.process
from std.process import ProcessGroup

def main() -> Result[(), AllocError | IoError | std.process.WaitError]:
    mut missing = std.process.command("plenty-no-such-program")?
    match missing.spawn():
        case Ok(_):
            print("started")?
        case Err(error):
            print(error)?
    mut sleeper = std.process.command("sleep")?
    sleeper.arg("60")?
    sleeper.process_group(ProcessGroup.NewSession)
    mut child = sleeper.spawn()?
    cancel = CancellationToken()?
    match child.wait_timeout(&std.time.milliseconds(50u32), &cancel)?:
        case Some(_):
            print("ended")?
        case Nothing:
            print("still running")?
            child.kill_group()?
    status = child.wait()?
    print(status.success(), status.code(), status.signal())?
    Ok(())
```
```output
IoError.System(2)
still running
False Option[i32].Nothing Option[i32].Some(9)
```

`System(2)` is the operating system's "no such file". `wait_timeout` gives up
after 50 milliseconds and leaves the child running. `NewSession` establishes
an isolated process group before execution. `kill_group` stops the child and
any descendants still in that group, and `wait` collects its status: ended by signal 9, with no exit code. Always wait for a
child you started, even after killing it; a dropped `Child` is not cleaned up.
Send group signals before waiting successfully: after reaping the leader, they
send nothing to avoid reaching a reused group ID. Descendants that create
another group or session escape this cleanup. See
[process groups and sessions](../../design/stdlib/process.md#process-groups-and-sessions).

For a child protocol that accepts an already open file, use
`command.inherit_file(&file)` and pass the returned descriptor in argv or the
environment. It owns a separate copy, so the original file can close before
spawn. Clear the command's copies after spawning if they are no longer needed;
children keep their own copies. The cursor and advisory lock are shared.
File inheritance also works with `NewSession` and `Stdio.File`; redirecting a
standard stream alone does not expose an extra descriptor to the child. See
[explicit file inheritance](../../design/stdlib/process.md#explicit-file-inheritance)
for the 64-file limit, errors and an executable example, and
[lock inheritance](../../design/stdlib/fs/lock.md#ownership-and-release) for a
lock that must outlive its runner.


See the references for [`std.env`](../../design/stdlib/env.md) and
[`std.process`](../../design/stdlib/process.md), including pipes you read and
write yourself.

To inspect CPU, memory, disk or process information without launching a command,
continue to [system information](system-information.md).
