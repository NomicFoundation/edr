---
area: rpc
surface: debug_traceCall
---

# debug_traceCall

Executes a call in the context of a block without committing it, and returns a Geth-style trace produced by the requested tracer.

## debug_traceCall.js-tracer-rejected

A request whose `tracer` option is a non-empty string that isn't the exact name of a built-in tracer MUST fail with an `INVALID_PARAMS` (`-32602`) error with the message `JS Tracer is not enabled`, instead of executing the call.

- **Applies to:** all chains, when the requested block exists and the call request is otherwise valid
- **Rationale:** JS tracers are not supported yet, so a custom tracer must fail instead of running the call without it. The distinct message lets clients tell it apart from a malformed tracer config.
