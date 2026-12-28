# Network and security

**Try it:** [Watch the network](../tutorial/network.md) · **Look it up:** [Network and security](../network.md)

## Whose connection is it?

Every connection belongs to a program, and the system keeps the list. The monitor asks for it every few seconds. On Linux the list also says how many bytes each TCP connection has carried so far. As with all counters, the speed is the difference between two looks, divided by the time between them.

**No packet is captured.** So the monitor needs no special rights, and it cannot see what is inside the traffic.

## Local or VPN?

A VPN looks to the system like one more network card with an address of its own. Every connection has an address at this end, and that tells which card it uses:

| Address at this end belongs to | Shown as |
| --- | --- |
| The VPN's card | VPN |
| Wi-Fi or cable, other end is a private address | Local network |
| Wi-Fi or cable, other end is anywhere else | Internet |

![A program's data goes to the VPN's card, is packed by the VPN program and leaves through the Wi-Fi. "Everything" counts it once, at the Wi-Fi.](../assets/theory/vpn.svg)

The VPN packs its traffic and sends it through the Wi-Fi or cable. So the same data passes two cards. *Everything* counts it only once, at the real card. The VPN program itself appears there with a connection to its server.

## Traces, not signatures

A virus scanner compares files with a list of known malware. The live checks do something else: they look for **behaviour** that is common in break-ins and rare otherwise.

**A shell on a wire.** A shell reads its commands from a terminal. After a break-in, attackers often connect its input straight to a network connection. The system knows what each program's input is, so this is visible.

**A program without a file.** A running program can delete its own file. It keeps running, but no scanner finds anything on the disk.

**A false name.** Parts of the Linux kernel appear in the process list with names like `kworker`. They never have a command line. A program with such a name *and* a command line is lying.

**The same door everywhere.** A worm tries one port on many machines. A browser also opens many connections, but they get answers.

**Another router behind the same address.** In a local network, a device can claim to be the router and read along. Its hardware address then changes while the connection stays up.

**Something new at the start.** Malware wants to survive a restart. The first time it runs, the monitor notes everything that starts by itself, and the keys that may log in. Later it reports what is new or different. It saves a checksum of each file, not its content.

## Red or yellow

Red is what is hard to explain innocently, or gives someone else control. Only red raises an alert. Everything else is yellow, because an alarm that is usually wrong is soon ignored.

For the same reason you can mark a finding as expected. This applies to exactly that cause. If a file that starts by itself changes again, that is a new finding.

## Limits

- **Time.** Between two looks lie up to 5 seconds. What is shorter may go unseen.
- **Rights.** Without administrator rights, details of other users' programs stay hidden.
- **Trust.** The monitor believes the system. Malware that has taken over the kernel can make it lie, and then no program on this PC can tell.
- **What was there before.** The list of programs that start by themselves takes the first look as normal. If the PC was already infected, that part stays quiet.
