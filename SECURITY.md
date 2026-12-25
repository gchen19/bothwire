# Security

## Report a problem

Report it privately on GitHub: open the repository's
[Security tab and choose **Report a vulnerability**](https://github.com/gchen19/bothwire/security/advisories/new).
Please do not open a public issue.

Say what an attacker needs, what they gain, and how to reproduce it, with the version
(`bothwire --version`) and your system.

One person maintains Bothwire, so:

- Reports are answered and fixed as time allows, the most serious first. No answer time
  or fix time is promised, and there is no reward.
- If you hear nothing for two weeks, add a comment to your report. It may have been missed.
- Please keep the problem private until a release fixes it, or for 90 days if none does.
- The fix is announced in an advisory and in the changelog. You will be named in the
  advisory unless you would rather not be.

## Supported versions

Only the newest release. Fixes come in a new release, and older versions do not get them.
For now the newest release is a pre-release.

## What to expect from Bothwire

Knowing this helps to tell a vulnerability from how it is meant to work.

- **Whatever is on the wire is untrusted.** Bothwire must handle any bytes from a device
  without crashing, running them or writing outside the folder you chose.
- **Any program you run can use your sessions.** The app, the CLI, scripts and the MCP
  server talk over local sockets in `/tmp` (macOS and Linux) or named pipes (Windows).
  There is no password. A program running as you can read a session and send to its
  device, just as it could open the port itself. That includes what you type, passwords
  too: the hex view keeps it, and so does a decoder that you turned on, until you clear
  them or close the session.
- **The MCP server gives an AI agent control of your devices.** It can send any data and
  change the control lines. Whether it has to ask you first is up to your MCP client.
  Text from a device can try to instruct the agent. The server warns the agent about
  that, which is advice and not a barrier.
- **Scripts run as you.** A Python script that you start from Bothwire can do whatever
  you can.
- **Releases are not signed yet.** `SHA256SUMS` shows that a download is complete, not
  who made it. Only download from this repository's
  [Releases page](https://github.com/gchen19/bothwire/releases).

## In scope

- Data from a device, or a file or file name received with XMODEM, YMODEM or ZMODEM,
  that runs code, writes outside the chosen folder, or replaces a file.
- A web page, or another user of the same computer, reaching a Bothwire session.
- A log export, decoder file or dictionary that runs code when it is opened.
- The MCP server doing something other than what the tool it was asked for says.
- The install scripts and the release process.

## Known limits

These are known. Improvements are welcome as normal issues and pull requests.

- The sockets have your system's default permissions, and Bothwire does not check who
  connects. On a computer you share with people you do not trust, set
  `BOTHWIRE_SOCKET_DIR` to a folder that only you can open, for the app and for every
  program that should reach it.
- The app's window has no content security policy. We know of no way for device data to
  run as code in it, but the policy would be a second barrier.

## Not in scope

- What a program that already runs as you, or a person at your unlocked computer, can do.
- An agent sending something harmful that you allowed it to send.
- Problems in a dependency that do not affect Bothwire. Report those to the dependency.
