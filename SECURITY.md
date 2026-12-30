# Security

## Report a problem

Please don't open a public issue. Use [Report a vulnerability](https://github.com/elijahroizman/writan/security/advisories/new), which only the maintainer can see. Say which version of Writan and which system you used, and what someone could do with it. If a file triggers it, attach one that shows the problem without private content.

Fixes go in the newest release. Older ones don't get their own.

## What counts

Writan opens files from strangers, shares documents over the internet and lets AI agents edit. A real problem gets past one of these:

- **A file can't do anything but show itself.** Opening a document must not run its macros or scripts, read other files, or send anything anywhere without the person asking.
- **Nobody joins without being let in.** A code or link lets someone ask. The host approves each person.
- **What's shared is readable only by the people in it.** Relays carry it and can't read it. The code directory only points to it.
- **A paired computer reaches only the folders chosen for it.** The helper on a server can do what the account that signed in can do, and no more.
- **Updates are signed.** Writan doesn't install one that isn't.
- **[PRIVACY.md](PRIVACY.md) is true.** Sending something it doesn't list is a security problem.

## What's meant to be that way

- Any program on this computer can reach Writan's MCP server and edit the documents that are open. It listens on this computer only, unless someone turns on sharing it over Tailscale, which lets in every device on their tailnet.
- An agent that's let into a document can read and change all of it, and what it sends to its own provider is up to the agent.
- People let into a document can keep a copy.
- Someone who takes over the code directory, or is on the same local network, could get in between two people when one joins with a code. Two computers that are paired to open each other's files show two words against that.
- An interface someone changed with an agent runs with the same access as Writan's own.

How sharing is protected is in [collaboration connections](docs/internals/collaboration-connections.md).
