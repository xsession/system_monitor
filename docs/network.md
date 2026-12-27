# Network and security

The Network page shows which programs use the network, and warns about signs of weak spots, malware and break-ins. It works while the monitor runs, also when the page is closed.

[![The Network page with two findings, traffic, programs and connections](assets/tutorial/network.png)](assets/tutorial/network.png)

*Example data.*

## Choose a network

**Show** decides which traffic you see:

| Choice | Shows |
| --- | --- |
| Everything | All connections of this PC |
| Without VPN | Only what goes through Wi-Fi or cable directly |
| Every VPN | Only what goes through a VPN |
| A single one | For example *VPN: wg0* |

A VPN is recognised by its name or type: WireGuard, OpenVPN, Tailscale, ZeroTier, Mullvad, NordVPN, Proton VPN and most others. If the chosen VPN disconnects, the choice stays and the lists become empty. That way you never mistake other traffic for VPN traffic.

**Also within this PC** adds connections between programs on this PC.

## What you see

- **Programs** adds up all connections of a program. Scripts and containers are named, as on the [Overview](sensors.md#programs).
- **Connections** shows the other end. `→` means that this PC called, `←` that it was called.
- **Open ports** lists the programs that accept connections, and from where.

| | Linux | Windows | macOS | Android |
| --- | --- | --- | --- | --- |
| Connections, programs, open ports | Yes | Yes | Yes | No |
| Speed of each network | Yes | Yes | Yes | No |
| Speed of each program | TCP only | No | No | No |

Many browsers use UDP for part of their traffic, so the programs can add up to less than the network's total. Connections inside a container are not listed one by one. To see programs of other users, start the monitor with administrator rights.

## Live checks

The monitor looks every 5 seconds, and every 2 seconds while the page is open. Red findings also raise an [alert](alerts.md), and reach your phone if you set that up.

| Finding | Level | Systems |
| --- | --- | --- |
| A shell takes its commands from a connection | Red | Linux |
| A program deleted its own file, or exists only in memory | Red | Linux |
| A program poses as part of the kernel | Red | Linux |
| A cryptocurrency miner is running | Red | Linux |
| A login worked after 10 or more wrong passwords | Red | Linux with SSH |
| A program tries the same port on 20 or more addresses | Red | All |
| The router changed its hardware address | Red | Linux |
| Docker's control port is open to others | Red | All |
| Windows Defender is off, or found something | Red | Windows |
| Someone is guessing SSH passwords | Yellow | Linux |
| Many connections to closed ports, as in a port scan | Yellow | Linux |
| A risky service is open to others, such as a database or remote desktop | Yellow | All |
| Something new starts by itself, or a new key may log in | Yellow | All |
| A program runs from a temporary folder and uses the network | Yellow | Linux |
| A network card records all traffic | Yellow | Linux |
| A second account with all rights | Yellow | Linux |
| Security updates are waiting | Yellow | Debian, Ubuntu; Defender's virus list |
| The processor has a known hole without protection | Yellow | Linux |
| The firewall is off | Yellow or note | All |

A finding that is over stays listed for 24 hours.

## When it finds something

1. Read what was seen. Many findings have a harmless cause, and the text names the usual ones.
2. If you know the cause, press **This is expected**. The same finding then stays quiet.
3. If you do not know it, disconnect the PC from the network and find out more. The commands shown only look; they change nothing.

!!! warning "This is no virus scanner"
    The checks look for a few well-known traces. They do not search files, and they can miss anything that is over within a few seconds. Malware with administrator rights can hide from them. "Nothing suspicious" is a good sign, not proof. Keep your system up to date and use a virus scanner as well.

## Privacy

Everything stays on this PC. The monitor does not read what is inside the traffic, does not look up addresses, and never contacts the other end. Connections are not saved.

Whoever can open the dashboard can see your connections. To turn the watch and all checks off, add this to the [settings file](settings.md) and restart:

```toml
watch_network = false
```
