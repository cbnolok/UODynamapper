# Desktop tool runtime boundary

The desktop launchers load the CLI or GUI library from the executable directory. Standalone Cargo binaries supply
`PackJobs::LOCAL`, including the static musl tools. The packaged runtime entries supply `PackJobs::SHARED`, which
loads the common library only when a shared job runs. Keep both paths through the same packer and options.

GNU/Linux launchers built with panic abort use the C process entry point. glibc passes the original arguments to
the Rust runtime library's initializer when the launcher opens it. The launcher protects closed standard file
descriptors and ignores SIGPIPE before loading the library. Keep the dispatch on the original process thread.

`uocf_rt_pack_job_v1` takes a borrowed binary request. The request, progress events, and result use the private
`udd_conv::runtime_jobs` encoding. Paths in that encoding use Unix bytes or Windows UTF-16. The caller and common
library own their respective allocations. ABI changes need matching release artifacts and a new symbol version.

Cancellation crosses the ABI as a callback and a result status. GUI progress callbacks can run on workers and must
return normally. The packer checks for cancellation between units of work. Once final package assembly starts, the
writer finishes so a stop does not leave an incomplete destination. Quick Convert can still discard its staging file
before replacing the destination. The legacy callbacks for other jobs continue to use their existing progress API.

BC encode and RDO device selections are process-wide within each library. Forward both selections in each request.
The common library serializes controlled pack jobs while applying those settings. Common logs are forwarded to the
frontend logger with their original target and level.
