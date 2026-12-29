# Study: a terminal keeper on Windows (#1568)

Status: study only. Windows behaviour is unchanged: a crash of hostd ends its terminals, and
`atlas hostd --check --json` says `keeper.problem: "unsupported"`. Nothing here was run on a Windows machine.

## Why the Unix design does not carry over

- On Unix the terminal is one descriptor, the PTY master. It can be copied into another process, so the keeper holds
  one copy and hostd another, and output never passes through the keeper.
- A ConPTY is a pseudo console handle (`HPCON`) from `CreatePseudoConsole`, plus two pipes the caller made. `HPCON`
  is not a kernel handle: it is a pointer into the creating process's own structure (it names the `conhost.exe` it
  started), so `DuplicateHandle` cannot move it, and `ResizePseudoConsole` and `ClosePseudoConsole` work only in the
  process that created it.
- The two pipe ends *are* kernel handles and can be duplicated. So the data path can be shared; size and lifetime
  cannot.

## Option: the keeper owns the ConPTY, hostd owns the pipes' duplicates

1. The keeper creates the pipes and the pseudo console and starts the program (it is the parent, so exit codes are
   known through the process handle).
2. It duplicates the input write end and the output read end into hostd (`DuplicateHandle` with
   `DUPLICATE_SAME_ACCESS`, the pid taken from the named pipe's client) and keeps its own copies.
3. Resize, signal and close become requests to the keeper, which owns the `HPCON`.
4. While hostd is away nobody reads the output pipe: conhost blocks on a full pipe and the program waits, as on Unix.

Protocol: the same frames over a named pipe (`atlas_core::ipc` already maps the socket path to one), with a handle
value in place of `SCM_RIGHTS`.

## Open questions, to answer with a prototype on a real machine

- Does conhost stay responsive when its reader disappears abruptly with a partly read buffer, and does a duplicate
  of the read end resume from the next byte? Microsoft documents that `ClosePseudoConsole` can block until the output
  is drained, so the keeper must never call it while nobody reads.
- Overlapped or synchronous pipes: a synchronous read pending in a killed hostd must not consume bytes.
- `resize` and the cursor query hostd answers at ConPTY start: the query must not be answered again by the second
  reader.
- Job objects: `TerminateProcess` on hostd must not end the keeper's job; the keeper must be outside any job with
  `KILL_ON_JOB_CLOSE` that hostd or the app is in.

## Recommendation

Feasible in principle, about the size of the Unix keeper plus Windows handle plumbing. Do it only with a prototype
that a Windows CI job runs: start a program, kill the reader, read the next line from a second process. No prototype
is added now, because it could not be run here.
