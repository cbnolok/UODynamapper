# uot-logging

Coloured terminal output and progress bars for the tools. Libraries write to the `log` facade as usual; a program calls one function at start to show the messages.

| Function | Use it for |
|---|---|
| `install_tracing_indicatif_logger()` | Command-line programs. Messages print above the progress bars instead of through them. |
| `install_paris_logger()` | Programs without progress bars. Prints coloured lines with a symbol per level. |
| `format_record()`, `format_message()` | Programs with a logger of their own, such as a log panel, that also want the coloured line |

`progress::ProgressBar` is a bar for the first logger. A bar made while another one runs is shown under it.

Both loggers show `info` and above. `RUST_LOG` changes that, for example `RUST_LOG=uocf=debug`.

`dynamapper` does not use this crate. It turns Bevy's log plugin off and has its own console logger, `dynamapper/src/console_logger.rs`.
