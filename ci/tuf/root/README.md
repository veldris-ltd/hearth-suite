# Root files of the update channels

`beta/1.root.json` and `stable/1.root.json`, then `2.root.json` and so on after each rotation. They
name the public keys that may sign Hearth Suite updates and are signed offline by the root keys
(ADR-HS-010). They contain no secret.

They are made at the root key ceremony and arrive by pull request. Never edit or delete one: clients
follow them in order from version 1. Until a channel has its first file here, nothing can be
released on it.
