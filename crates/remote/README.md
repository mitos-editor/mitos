# remote

Local requests for a running Mitos editor. This crate owns JSON messages,
bounded request and reply framing, and per-user Unix sockets or Windows named
pipes. The caller supplies the directory, listener name, and request handler.

Each client sends one newline-terminated JSON request and leaves the connection
open until the reply arrives. Closing the connection drops the pending handler.
The editor integration lives in `term::remote`. See the [user guide](../../book/src/remote.md)
for CLI examples.
