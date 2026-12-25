# SP-04 notes
- The worker's loop body is `Worker::tick(command, director, settings, make)` in `terminal_area/ghosts.rs`; tests call it with no thread. The kept error is `Worker::keep_error`.
- Quit: `background::quit_now` begins every host's end and waits in a task; `end_kiln` drops the hosts first, so `on_app_quit` does not wait again. From inside a `TerminalArea` update call it with `cx.defer(quit_now)`.
- `ghost::director::log_file` is public now, for `LogCache`.
- `queue::read` lists every Not Started Ticket, so `held` has blocked ones with no parent too.
- With Ghosts off, a director is made only for a saved `running` run, and a failure to make it is not shown (another director holds the lock).
