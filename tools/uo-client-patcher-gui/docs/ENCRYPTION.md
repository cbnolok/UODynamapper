# Encryption

The official clients encrypt their traffic. A server that does not know a client's ciphers needs a client without them.
The patcher removes them from Enhanced Client and Kingdom Reborn executables, and from the early Classic clients 1.23 to
1.25.36. Later Classic clients are not supported.

Every control is off by default, and each can be used alone.

| Control in the patcher | `uocf-cli exe patch` | Clients | What it does |
|---|---|---|---|
| Remove login encryption | `--no-login-encryption` | Enhanced, Kingdom Reborn | Sends the account login in plain text |
| Remove game encryption | `--no-game-encryption` | Enhanced, Kingdom Reborn | Sends and reads the game traffic in plain text |
| Bypass KR handshake | `--bypass-kr-handshake` | Kingdom Reborn | Enters the game at once, without the key exchange |
| Remove login and game encryption | `--no-encryption` | Early Classic | Removes the one cipher that login and game share |

For Enhanced Client and Kingdom Reborn, `--no-encryption` is a shortcut for all the controls that apply. For example:

```
uocf-cli exe patch UOKR.exe --output UOKR_plain.exe --no-encryption --login-server 127.0.0.1:2593
```

## What the server must accept

With all the controls on, the server must:

1. read the connection seed, the account login (packet 0x80) and the game login (0x91) unencrypted;
2. send its game packets unencrypted, but still Huffman-compressed. The patch leaves the compression alone.

With login encryption kept, the server needs the client's login keys. This prints them, with the protocol version the
client reports:

```
uocf-cli exe show UOKR.exe --crypt-keys
```

## Kingdom Reborn

An unpatched Kingdom Reborn client waits for a key exchange before it enters the game: the server sends packet 0xE3 and
the client answers 0xE4. A server without that exchange leaves the client waiting, and needs the bypass.

- **Remove game encryption** alone keeps the exchange: the server must still send 0xE3 and accept 0xE4.
- **Bypass KR handshake** alone already gives plain game traffic, since the exchange is what starts the game ciphers. The
  account login stays encrypted.

## Early Classic clients

Login and game share one cipher, so there is one control, and the separate options are refused. In the original 1.23 and
1.25 it also removes the cipher of the data coming from the server.

Plain traffic is not enough for a login with these clients. They speak older login messages than later clients, and 1.23
and 1.25 expect game data without compression. The server must support that.

## When a control is not available

The patcher finds each cipher by the shape of its code, not by the version number. A cipher that is not found exactly
once cannot be removed: the control is greyed in the window, and the command stops without writing. `uocf-cli exe show`
lists what was found, and whether each cipher is on, removed or partly removed.

The code behind this page is described in [Where the ciphers are](research/client-encryption-sites.md).
