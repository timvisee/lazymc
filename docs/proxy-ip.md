# Proxy IP

lazymc acts as a proxy most of the time. Because of this the Minecraft server
will think all clients connect from the same IP, being the IP lazymc proxies
from.

This breaks IP banning (`/ban-ip`, amongst other IP related things). This may be
a problematic issue for your server.

Luckily, this can be fixed with the [proxy header](#proxy-header). lazymc has
support for this, and can be used with a companion plugin on your server.

If lazymc itself runs behind a proxy, it can also
[read the `PROXY` header](#receiving-the-proxy-header) to learn the real client
IP.

## Proxy header

The `PROXY` header may be used to notify the Minecraft server of the real client
IP.

When a new connection is opened to the Minecraft server, the Minecraft server
will read the `PROXY` header with client-IP information. Once read, it will set
the correct client IP internally and will resume communicating with the client
normally.

To enable this with lazymc you must do two things:
- [Modify the lazymc configuration](#configuration)
- [Install a companion plugin](#server-plugin)

## Configuration

To use the `PROXY` header with your Minecraft server, set `server.send_proxy_v2`
to `true`.

[`lazymc.toml`](../res/lazymc.toml):

```toml
# -- snip --

[server]
send_proxy_v2 = true

# -- snip --
```

Other related properties, you probably won't need to touch, include:

- `server.send_proxy_v2`: set to `true` to enable `PROXY` header for Minecraft server
- `join.forward.send_proxy_v2`: set to `true` to enable `PROXY` header forwarded server, if `forward` join method is used
- `rcon.send_proxy_v2`: set to `true` to enable `PROXY` header for RCON connections for Minecraft server

## Server plugin

Install one of these plugins as companion on your server to enable support for
the `PROXY` header. This requires Minecraft server software supporting plugins,
the vanilla Minecraft server does not support this.

If lazymc connects to a Spigot compatible server, use any of:

- https://github.com/riku6460/SpigotProxy ([JAR](https://github.com/riku6460/SpigotProxy/releases/latest))
- https://github.com/timvisee/spigot-proxy

If lazymc connects to a BungeeCord server, use any of:

- https://github.com/MinelinkNetwork/BungeeProxy

## Warning: connection failures

Use of the `PROXY` header must be enabled or disabled on both lazymc and your
Minecraft server using a companion plugin.

If either of the two is missing or misconfigured, it will result in connection
failures due to a missing or unrecognized header.

## Warning: fake IP

When enabling the `PROXY` header on your Minecraft server, malicious parties may
send this header to fake their real IP.

To solve this, make sure the Minecraft server is only publicly reachable through
lazymc. This can be done by setting the Minecraft server IP to a local address
only, or by setting up firewall rules.

## Receiving the proxy header

If lazymc runs behind another proxy, such as
[mc-router](https://github.com/itzg/mc-router), lazymc sees that proxy's IP for
every client. To fix this, set `public.proxy_address`. lazymc then opens a
second listener on that address, which expects a `PROXY` protocol v2 header at
the start of every connection and takes the client IP from it.

[`lazymc.toml`](../res/lazymc.toml):

```toml
# -- snip --

[public]
address = "0.0.0.0:25565"
proxy_address = "127.0.0.1:25566"

# -- snip --
```

Then point your proxy at `127.0.0.1:25566` and enable sending the `PROXY` v2
header there (for mc-router: `-use-proxy-protocol`).

`public.address` keeps working as before alongside it. Clients that connect to
it directly are handled as usual, with their own IP.

`public.proxy_address` must be an IP and port, such as `127.0.0.1:25566` or
`[::1]:25566`. lazymc refuses to start with anything else.

The client IP read from the header is used for IP bans and logs, and is passed
on to your Minecraft server if `server.send_proxy_v2` is enabled. A connection
on this listener without a valid `PROXY` v2 header within 5 seconds is dropped.
Version 1 headers are not supported.

Only make this address reachable by your proxy: anyone who can connect to it
can claim to be any IP.
