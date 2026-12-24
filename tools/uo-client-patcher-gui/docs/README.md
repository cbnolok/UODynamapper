# Client patcher documentation

To use the patcher, read [its guide](../README.md), then these pages when you connect to another server:

- [Login server](LOGIN_SERVER.md): where each client keeps the address, and how to change it.
- [Encryption](ENCRYPTION.md): what each control removes, and what the server must accept.

## Research notes

These are for people who work on the patcher or on a server. They hold addresses, byte patterns and packet layouts.

| Note | Content |
|---|---|
| [Login server sites](research/login-server-sites.md) | The code that reads each address, the patch and a survey of builds |
| [Cipher sites](research/client-encryption-sites.md) | Each cipher and its patch, login keys, KR builds, Sphere's cipher table |
| [Dynamic KR patch resolution](research/DYNAMIC_PATCHING.md) | How the KR handshake bypass finds its code in an unknown build |
| [KR executable coverage](research/kr-build-coverage.md) | The Kingdom Reborn builds checked |
| [Kingdom Reborn login](research/uokr_login.md) | Classes, cipher, handshake and byte patches |
| [Enhanced Client login](research/uosa_login.md) | Login flow, packets, cipher code and recovered names |
| [Early Classic rotation ciphers](research/classic-rotation-cipher.md) | Keys, state arithmetic, patch and validation |
| [Early Classic login sequences](research/early-classic-login.md) | Packet layouts of the eight early builds |
| [Sphere and early Classic clients](research/SPHERE_CLASSIC_COMPATIBILITY.md) | What the Sphere server supports, and what is missing |
| [Sphere and Kingdom Reborn](research/SPHERE_KR_COMPATIBILITY.md) | Packet formats after the login, and the server patch |

The replacement code of the KR bypass is in [kr-plaintext-game-login.s](research/kr-plaintext-game-login.s) and, for the
2.45 builds, [kr-legacy-plaintext-game-login.s](research/kr-legacy-plaintext-game-login.s). The Ghidra scripts that name
the login code are in [ghidra-login-names](../../../docs/client_research/ghidra-login-names/README.md).
