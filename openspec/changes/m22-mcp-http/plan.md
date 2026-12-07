# Implementation plan — MCP over StreamableHTTP

1. **Feature flag first**, then build the service beside the router in `serve()`.
2. **Gate before protocol**: reuse `AuthContext::check`, add the method gate, then call the service.
3. **Body type**: box REST bodies; MCP's `BoxResponse` is already the same type.
4. **Host list**: pure helper, tested, with the env escape hatch documented.
5. **Tests against a real socket** — the protocol cannot be exercised through a router function —
   with an explicit multi-thread runtime so the blocking test client cannot starve the acceptor.

## Risks

- **Two transports, one path.** The router never classifies `/mcp`; the connection loop owns it. A
  test pins that.
- **DNS rebinding.** Explicit Host list; `0.0.0.0` is not a wildcard.
- **Test hangs.** The integration test uses `block_on(serve)` on a multi-thread runtime, not a
  current-thread runtime plus a blocking channel recv.
