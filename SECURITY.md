# Security policy

## Supported versions

Only the latest release gets security fixes.

## Reporting a vulnerability

Please do not open a public issue. Report the problem privately through
GitHub's "Report a vulnerability" button (Security tab of the repository),
with a description and, if you can, a file or command that triggers it. You
should get an answer within a week.

## Scope

These are in scope:

- the decoder reading untrusted input (WAV, Y4M, pack files, session
  snapshots);
- the C, Python, WebAssembly and UniFFI interfaces;
- the `morse` CLI.

The CLI passes non-WAV/Y4M files to `ffmpeg` as a separate program. Bugs in
ffmpeg itself belong upstream. The web pages in `web/` and
`scripts/light-serve.py` are local test setups: the server binds to
127.0.0.1 only and is not meant to be exposed to the internet.
