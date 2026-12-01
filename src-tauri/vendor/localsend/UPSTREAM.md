# LocalSend Rust core

This is the `packages/core` directory from [LocalSend revision
44f48f18a5503c43873570ff489d27ff1983e198](https://github.com/localsend/localsend/tree/44f48f18a5503c43873570ff489d27ff1983e198/packages/core),
with the upstream Apache 2.0 license copied from the repository root.
Vendoring the crate avoids fetching the upstream Flutter Git submodule.
FruityTransfer enables the HTTP and multicast features and uses the v2 API.

FruityTransfer modifies `src/http/server/common/save.rs` to support a staged
file target that waits for the application to publish a verified file before
reporting success to the sender.

FruityTransfer also modifies the HTTP control paths to cap request and response
bodies at 256 KiB. The server applies a 10-second control request read deadline
and a 10-second header read deadline. Incoming TLS handshakes have an 8-second
deadline. The file transfer routes still stream file data.
