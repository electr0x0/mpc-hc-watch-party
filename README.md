# MPC-HC Watch Party

Watch local videos in sync with friends in [MPC-HC](https://github.com/clsid2/mpc-hc) (Media Player Classic Home Cinema). Like Jellyfin's SyncPlay, but without a media server: everyone plays their own copy of the file, and play, pause and seek are shared.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/party-dark.png">
  <img src="docs/party-light.png" alt="A party: who is ready on the left, chat on the right, and the shared timeline below">
</picture>

One small Windows program. Nothing to install, no account, no ports to open.

## Use it

1. Everyone needs MPC-HC and the same video.
2. Start `mpc-hc-watch-party.exe` (download it from [Releases](https://github.com/electr0x0/mpc-hc-watch-party/releases) or build it yourself).
3. Click **Start a party**, then **Copy invite**, and send it to your friends. They paste the whole invite into the join box.
4. Open your video from the app, drop it onto the window, or open it in MPC-HC.
5. Click **I'm ready**.

The first video opened in a party is paused at the start. Anyone who opens theirs later jumps to where the party is.

## Features

- **Stays in step.** Play, pause and seek are shared. Small differences are smoothed out by playing slightly slower, not by jumping.
- **Ready check.** See who is ready, and optionally start with a 3-2-1 countdown once everyone is.
- **Chat, also over the video.** Times such as `12:30` in a message become links that take everyone there.
- **Different releases.** Set an offset if your copy has a longer intro. You are told when a friend's video has a different length.
- **Pause when someone leaves**, if you turn it on.
- **Mini player**, notification area icon, light and dark appearance, and a command list on `Ctrl+K`.
- **Your own server**, with or without a password.

## Keyboard shortcuts

| Shortcut | Action |
|---|---|
| `Alt+P` | Play or pause |
| `Alt+Left` / `Alt+Right` | Back / forward 10 seconds |
| `Ctrl+J` | Jump to a time |
| `Alt+R` | Ready or not ready |
| `Ctrl+T` | Add the current time to your message |
| `Ctrl+O` | Open a video |
| `Alt+C` | Copy the invite |
| `Alt+M` | Mini player |
| `Ctrl+K` | All commands |
| `Ctrl+,` | Settings |

## How it works

The app is a companion to an unmodified MPC-HC. It controls the player through MPC-HC's remote-control API (`WM_COPYDATA`) and meets your friends on a [Syncplay](https://syncplay.pl) server. Official Syncplay users can join too, using the party code as their room name.

- **Shared with the server and the party:** your display name, the party code, the length of your video, your position, whether you are paused, whether you are ready, and your chat messages. The server also sees your IP address.
- **Not shared:** the video, its file name, its location, or your list of recent videos.

The default server is Syncplay's public one, `syncplay.pl:8999`. To use your own, run a [Syncplay server](https://syncplay.pl/guide/server/) and enter its address in Settings. A server password is only sent over an encrypted connection, so a server with a password needs TLS set up.

Settings, recent parties and recent videos are kept on your PC in `%APPDATA%\mpc-hc-watch-party\settings.txt`. The server password in it is encrypted for your Windows account.

## Build

Run `build.cmd` on 64-bit Windows 10 or 11. It uses the C# compiler that ships with Windows, runs the tests, and puts `mpc-hc-watch-party.exe` in `bin/`.

## License

[MIT](LICENSE)
