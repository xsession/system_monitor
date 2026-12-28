# Protecting the dashboard

The dashboard can start tests, end your programs, and shows a lot about your PC. A web server on your own PC also has a special weakness: every website you visit runs in the same browser. This is what protects it.

**Try it:** [Keep it running](../tutorial/keep-running.md) · **Look it up:** [Settings](../settings.md)

## Closed by default

The server listens on `127.0.0.1` only. Other devices cannot connect at all. To open it to the network you must set an address **and** a token of at least 8 characters. Without the token, it does not start.

## Three checks

![A request passes three checks: the host name, the monitor's own header, and the token. Each keeps out a different kind of visitor.](../assets/theory/security.svg)

**Host name.** An attacker can make a name they own point at your PC, so that your browser takes your dashboard for part of their website. The request then still carries their name, and the monitor refuses it. This check applies while the dashboard is limited to this PC. Once it is open to the network, the token does this job.

**Own header.** A foreign website can make your browser *send* a request, but it cannot add this header without asking the monitor first, and the monitor never agrees. Without it, nothing can be changed or started.

**Token.** It decides who on the network may come in. It is compared in constant time, so that the time to answer does not reveal how much of a guess was right.

The page may also only load its own files, and other websites cannot embed it.

## Programs and secrets

The dashboard can never set a program to run, a phone service or its password. These exist only in the [settings file](../settings.md). The one secret it takes is the key for the [assistant](../assistant.md)'s model. It never shows that key again, and deletes the key of a model server when you change the server's address. So even someone who has the token cannot use the dashboard to run a program of their own on your PC.

## What it does not protect against

- **Listening in.** The connection is not encrypted. In a network you do not trust, use a VPN or an SSH tunnel.
- **Someone with the token.** They see everything, can end your programs, can start tests, which load the PC, and can ask the assistant, which may cost you money.
- **Programs on the same PC.** On `127.0.0.1` no token is needed, so other programs and users of this PC can open the dashboard. Only a monitor that runs as root on Linux or macOS always has one, because it could give away root's rights: [it makes the token itself](../install.md#start-with-the-pc). Set a token if that matters to you elsewhere, or keep them from ending your programs with [`end_programs = false`](../memory.md#get-memory-back).

## Rights

The monitor runs with your own rights and does not ask for more. Some values need an administrator and are simply missing otherwise. If you run it as a [system service](../install.md#start-with-the-pc) with full rights, keep it on `127.0.0.1`.
