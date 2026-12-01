# demonsend IPC protocol

The daemon exposes a line-delimited JSON control protocol. Every request and
response is one JSON object on one line. The protocol version is `1` and is
carried in the `v` field of both requests and responses.

This document describes the wire format spoken by the daemon. The `demonsend`
CLI uses the same protocol for `status`, `send`, `pending`, and the other
subcommands; `demonsend subscribe` prints the `data` payload of each event.

## Transport

### Unix

On Linux and macOS the daemon binds a Unix domain socket:

```
$XDG_RUNTIME_DIR/demonsend/demonsend.sock
```

If `XDG_RUNTIME_DIR` is unset or empty, the socket is placed at
`~/.local/state/demonsend/demonsend.sock`. `--socket` (or
`DEMONSEND_SOCKET`) overrides the path; the `socket` setting in `config.toml`
is used when neither is given. The socket directory is created with
mode `0700` and the socket itself with mode `0600`.

Clients connect, write newline-terminated UTF-8 JSON, and read newline-
terminated JSON. A connection may carry multiple requests; responses are
returned in order. `subscribe` takes over the connection (see below).

### Non-Unix fallback

On platforms without Unix sockets the daemon binds an ephemeral loopback TCP
port and writes a JSON file named `demonsend.port` next to the configured
socket path:

```json
{"port": 49152, "token": "0123abcd..."}
```

The first line sent on every connection must be the token exactly. The daemon
replies `{"v":1,"ok":false,"error":"invalid IPC token"}` and closes the
connection when it does not match. After a valid token, requests use the same
framing as above.

## Envelopes

Requests carry the protocol version and the command:

```json
{"v":1,"cmd":"status"}
```

`cmd` selects the command. Command parameters are flattened next to `v` and
`cmd`; there is no nested `params` object.

Successful responses carry a `data` payload:

```json
{"v":1,"ok":true,"data":{"session":"9f0c...","accepted":2}}
```

Failed responses carry a human-readable `error` and no `data`:

```json
{"v":1,"ok":false,"error":"unknown pending session 9f0c..."}
```

Fields:

| Field | Type | Meaning |
| --- | --- | --- |
| `v` | integer | Protocol version. Requests must use `1`; responses always use `1`. |
| `ok` | boolean | Whether the command succeeded. |
| `data` | any | Result payload. Present only when `ok` is `true`. |
| `error` | string | Failure description. Present only when `ok` is `false`. |
| `cmd` | string | Request command name, in `snake_case`. |

A request with missing `v`, a version other than `1`, invalid JSON, or an
unknown command receives an `ok:false` response. The connection remains usable
after a malformed request.

## Commands

| Command | Parameters | Success `data` |
| --- | --- | --- |
| `status` | none | Status object |
| `devices` | none | Array of peer objects |
| `pending` | none | Array of pending request objects |
| `accept` | `session`, optional `all`, optional `files` | `{"session": ..., "accepted": n}` |
| `reject` | `session` | `{"session": ..., "rejected": true}` |
| `send` | `target`, `paths`, optional `pin` | `{"session": ...}` |
| `cancel` | `session` | `{"session": ..., "cancelled": true}` |
| `share` | `paths` | `{"files": n}` |
| `pin` | optional `value` | `{"set": bool}` |
| `stop` | none | `{"stopped": true}` |
| `subscribe` | none | Acknowledgement, then an event stream |

### `status`

```json
{"v":1,"cmd":"status"}
```

```json
{
  "v": 1,
  "ok": true,
  "data": {
    "pid": 4242,
    "alias": "Studio Mac",
    "fingerprint": "5E9F0C...C2A1",
    "port": 53317,
    "socket": "/run/user/1000/demonsend/demonsend.sock",
    "pending": 0,
    "shared": 0
  }
}
```

| Field | Type | Meaning |
| --- | --- | --- |
| `pid` | integer | Daemon process id. |
| `alias` | string | Device name advertised to peers. |
| `fingerprint` | string | Device certificate fingerprint, uppercase hexadecimal SHA-256. |
| `port` | integer | Transfer listener port. |
| `socket` | string | Control socket path. |
| `pending` | integer | Number of incoming requests waiting for a decision. |
| `shared` | integer | Number of files currently exposed by `share`. |

If the node is already shutting down, `status` instead returns
`{"running": false, "pid": ..., "socket": ...}`.

### `devices`

```json
{"v":1,"cmd":"devices"}
```

The `data` value is an array of discovered peers:

```json
{
  "v": 1,
  "ok": true,
  "data": [
    {
      "id": "3F2A9C...",
      "alias": "Pixel 9",
      "addr": "192.168.1.23:53317",
      "protocol": "https",
      "verified": true,
      "last_seen_secs": 4,
      "device": {
        "alias": "Pixel 9",
        "version": "2.2",
        "fingerprint": "3F2A9C...",
        "port": 53317,
        "protocol": "https",
        "download": false
      }
    }
  ]
}
```

| Field | Type | Meaning |
| --- | --- | --- |
| `id` | string | Peer fingerprint. |
| `alias` | string | Peer device name. |
| `addr` | string | Last observed `ip:port`. |
| `protocol` | string | `http` or `https`. |
| `verified` | boolean | Whether the peer presented a certificate that matched its fingerprint. |
| `last_seen_secs` | integer | Seconds since the peer was last observed. |
| `device` | object | The peer's LocalSend device announcement, as sent by the peer. |

### `pending`

```json
{"v":1,"cmd":"pending"}
```

The `data` value is an array of incoming transfers awaiting a decision:

```json
{
  "v": 1,
  "ok": true,
  "data": [
    {
      "session": "9f0c8a...",
      "sender": "Pixel 9",
      "fingerprint": "3F2A9C...",
      "addr": "192.168.1.23:53317",
      "total_size": 10485760,
      "files": [
        {
          "id": "file-1",
          "name": "photo.jpg",
          "size": 10485760,
          "mime": "image/jpeg"
        }
      ],
      "text_preview": null
    }
  ]
}
```

| Field | Type | Meaning |
| --- | --- | --- |
| `session` | string | Session id to pass to `accept` or `reject`. |
| `sender` | string | Sender device name. |
| `fingerprint` | string or null | Sender certificate fingerprint, when known. |
| `addr` | string | Observed sender address. |
| `total_size` | integer | Total bytes offered. |
| `files` | array | Offered files. |
| `files[].id` | string | File id to pass in `accept.files`. |
| `files[].name` | string | File name. |
| `files[].size` | integer | File size in bytes. |
| `files[].mime` | string | MIME type. |
| `text_preview` | string or null | Preview text for text/clipboard offers. |

Queued requests expire after about 55 seconds and are then rejected. At most
32 requests are queued; a new request beyond that rejects the oldest one.

### `accept`

```json
{"v":1,"cmd":"accept","session":"9f0c8a...","files":["file-1"]}
```

| Parameter | Type | Default | Meaning |
| --- | --- | --- | --- |
| `session` | string | required | Session id from `pending` or an `incoming` event. |
| `all` | boolean | `false` | Accept every offered file. |
| `files` | array of strings | `[]` | File ids to accept when `all` is false. |

The daemon accepts every file when `all` is `true` or `files` is empty. An
unknown session or file id returns an error; the request stays queued in that
case.

```json
{"v":1,"ok":true,"data":{"session":"9f0c8a...","accepted":1}}
```

`accepted` is the number of files accepted.

### `reject`

```json
{"v":1,"cmd":"reject","session":"9f0c8a..."}
```

```json
{"v":1,"ok":true,"data":{"session":"9f0c8a...","rejected":true}}
```

### `send`

```json
{"v":1,"cmd":"send","target":"3F2A9C...","paths":["/home/user/report.pdf"]}
```

| Parameter | Type | Meaning |
| --- | --- | --- |
| `target` | string | Peer fingerprint, unique verified alias, or `host:port`. |
| `paths` | array of strings | Files and directories to send. Must not be empty. |
| `pin` | string, optional | PIN required by the receiving peer. |

Target resolution, in order:

1. A case-insensitive fingerprint match selects that peer with pinned
   certificate trust.
2. A case-insensitive alias match selects the peer only when exactly one
   verified peer matches. An unverified match returns an error asking for the
   fingerprint; multiple matches return an ambiguity error.
3. Anything else is parsed as a socket address or resolved as a host name and
   used with trust-on-first-use.

`send` returns after the transfer has been prepared:

```json
{"v":1,"ok":true,"data":{"session":"5b2d7e..."}}
```

Progress and completion arrive on the `subscribe` stream as `progress`,
`send_finished`, and `send_failed` events.

### `cancel`

```json
{"v":1,"cmd":"cancel","session":"5b2d7e..."}
```

```json
{"v":1,"ok":true,"data":{"session":"5b2d7e...","cancelled":true}}
```

An unknown outgoing session is an error.

### `share`

```json
{"v":1,"cmd":"share","paths":["/home/user/report.pdf","/home/user/screenshots"]}
```

```json
{"v":1,"ok":true,"data":{"files":4}}
```

`share` publishes the given files and directories through the download
surface and enables the browser download page. A later `share` replaces the
current set. While sharing is active, the node serves:

- `GET /` — browser download page.
- `POST /api/localsend/v2/prepare-download`
- `GET /api/localsend/v2/download`

There is no separate clear command; stopping the daemon ends the share.

### `pin`

```json
{"v":1,"cmd":"pin","value":"1234"}
```

| Parameter | Type | Meaning |
| --- | --- | --- |
| `value` | string or null, optional | New receive PIN. Omit or send `null` to clear it. |

PINs must be at least four characters. An invalid PIN returns an error.

```json
{"v":1,"ok":true,"data":{"set":true}}
```

`set` is `true` when a PIN is active and `false` when it was cleared.

### `stop`

```json
{"v":1,"cmd":"stop"}
```

```json
{"v":1,"ok":true,"data":{"stopped":true}}
```

The response is sent before shutdown begins. Pending requests are rejected,
outgoing transfers are cancelled, and the socket is removed.

### `subscribe`

```json
{"v":1,"cmd":"subscribe"}
```

The daemon acknowledges the subscription and then streams events on the same
connection until the client disconnects or the daemon shuts down:

```json
{"v":1,"ok":true,"data":{"subscribed":true}}
{"v":1,"ok":true,"data":{"event":"incoming","session":"9f0c8a...","sender":"Pixel 9","files":1,"bytes":10485760,"accepted":false,"pending":1}}
```

Each event is wrapped in a normal response envelope. `demonsend subscribe`
unwraps the envelope and prints only the `data` object, one JSON object per
line.

## Events

| `event` | Fields | Meaning |
| --- | --- | --- |
| `register` | `addr`, `alias`, `fingerprint`, `verified` | A peer registered with the node. |
| `progress` | `session`, `file`, `bytes` | Cumulative bytes for an incoming or outgoing file. |
| `session_ended` | `session`, `reason` | An incoming session ended. |
| `incoming` | `session`, `sender`, `files`, `bytes`, `accepted`, optional `pending` | An incoming request was queued or auto-accepted. |
| `send_finished` | `session` | An outgoing transfer completed. |
| `send_failed` | `session`, `error` | An outgoing transfer failed. |
| `cancel_received` | `ip`, `session` | A receiver cancelled an outgoing session. |

`session_ended.reason` is one of `finished`, `cancelled`, `failed`, or
`timeout`.

`incoming` examples:

```json
{"event":"incoming","session":"9f0c8a...","sender":"Pixel 9","files":2,"bytes":10485760,"accepted":false,"pending":1}
```

```json
{"event":"incoming","session":"9f0c8a...","sender":"Pixel 9","files":2,"bytes":10485760,"accepted":true}
```

`pending` is present only when the request was queued. It is omitted when the
daemon accepted the request automatically.

`send_failed.error` has terminal control characters removed before it is
forwarded.

## Limits

| Limit | Value |
| --- | --- |
| Pending incoming requests | 32 |
| Decision window for a queued request | about 55 seconds |
| Retained outgoing transfer handles | 64 |
| Event buffer per subscriber | 256 events |

A subscriber that falls behind loses events rather than blocking the daemon.
Slow subscribers should reconnect if they need a fresh view; `status`,
`devices`, and `pending` always return current state.

## Examples

Print daemon status with `nc`:

```sh
printf '%s\n' '{"v":1,"cmd":"status"}' \
  | nc -U "${XDG_RUNTIME_DIR:-$HOME/.local/state}/demonsend/demonsend.sock"
```

Stream events:

```sh
printf '%s\n' '{"v":1,"cmd":"subscribe"}' \
  | nc -U "${XDG_RUNTIME_DIR:-$HOME/.local/state}/demonsend/demonsend.sock"
```

Accept every file in a queued session:

```sh
printf '%s\n' '{"v":1,"cmd":"accept","session":"9f0c8a..."}' \
  | nc -U "${XDG_RUNTIME_DIR:-$HOME/.local/state}/demonsend/demonsend.sock"
```
