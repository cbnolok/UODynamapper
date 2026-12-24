# Login server

How to make a client connect to another server. Each client family keeps the address in its own place:

| Client | Where the address is | How to change it |
|---|---|---|
| Classic (`client.exe`) | `uo.cfg`, then the file its `LoginServerFile` key names, or `login.cfg` | A new `login.cfg` |
| Enhanced Client (`UOSA.exe`) | In the executable: one or two public hosts and ports | A patched copy of the executable |
| Kingdom Reborn (`UOKR.exe`) | In the executable: one IPv4 address and port | A patched copy of the executable |

An Enhanced or Kingdom Reborn folder may also hold `LoginServers*.xml` files. The clients never read them, so editing
them changes nothing.

To see the address a client uses now:

```
uocf-cli login show <client folder>
```

The address is only half of a connection to another server: see [Encryption](ENCRYPTION.md) for the other half.

## Classic

The server lines look like this, one server a line, with the port after a comma. A host name works too.

```
LoginServer=127.0.0.1,2593
BackupLoginServer=login.example.com,7775
```

- In the patcher, edit the lists in the **Login server** section and press **Save login.cfg as…**. This is separate from
  the executable patch.
- On the command line:

  ```
  uocf-cli login set <client folder> --output <new login.cfg> --server 127.0.0.1:2593
  ```

  Repeat `--server` for more servers, and use `--backup-server` for the backup lines.

Both keep the comments and the other lines of the file, and write a copy: put it in the client folder yourself.

## Enhanced Client

Recent builds hold two public hosts and two ports, and pick a host and a port at random at each login. So the usual
choice is one address for all of them, which is what the patcher does by default and what `--login-server` does:

```
uocf-cli exe patch UOSA.exe --output UOSA_local.exe --login-server 127.0.0.1:2593
```

The host is an IPv4 address or a name. It must fit the place of the old one: 15 characters in most builds, but 11 in the
second place of build 4.0.115.0. The patcher shows the limit. When a longer host fits only the first place, check
**Route both public host choices to slot 1**: the client then always takes the first host.

To set each host and port on its own, uncheck **Use one address for all public slots**, or use `--login-host N=HOST` and
`--login-port N=PORT`. `uocf-cli exe show` lists the numbers.

## Kingdom Reborn

The address is stored as a number, so only an IPv4 address such as `127.0.0.1` works, not a name:

```
uocf-cli exe patch UOKR.exe --output UOKR_local.exe --login-server 127.0.0.1:2593
```

The code behind this page is described in [Where the clients keep their login server](research/login-server-sites.md).
