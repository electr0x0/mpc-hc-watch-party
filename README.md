# Watch Party

Host a watch party with your own video files. Watch movies and shows in sync with friends, each in [VLC](https://www.videolan.org/vlc/) or [MPC-HC](https://github.com/clsid2/mpc-hc). Like Jellyfin's SyncPlay, but without a media server: everyone plays their own copy of the file, and play, pause and seek are shared.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/party-dark.png">
  <img src="docs/party-light.png" alt="A party: the film and who is ready on the left, chat on the right, and the shared timeline below">
</picture>

One small Windows program. Nothing to install, no account, no ports to open.

## Use it

1. Everyone needs MPC-HC or VLC, and the same video. Friends can use different players.
2. Start `watch-party.exe` (download it from [Releases](https://github.com/electr0x0/watch-party/releases) or build it yourself).
3. Click **Start a party**, then **Copy invite**, and send it to your friends. They paste the whole invite into the join box.
4. Open your video from the app, drop it onto the window, or open it in the player the app started.
5. Click **I'm ready**.

The first video opened in a party is paused. Anyone who opens theirs later jumps to where the party is.

## Features

- **Stays in step.** Play, pause and seek are shared. Small differences are smoothed out by playing slightly slower, not by jumping.
- **Continue watching.** Your history and where you stopped, kept only on your PC. Turn it off, remove single videos or clear it all.
- **Posters and descriptions.** Found from the file name and the same for everyone in the party. Pick another title if the guess is wrong, or turn it off.
- **Get the file from a friend.** Someone who also has the video on a server can share a direct link. Downloads can pause and go on, and are checked to be the very same file.
- **Ready check.** See who is ready, and optionally start with a 3-2-1 countdown once everyone is.
- **Chat, also over the video.** Times such as `12:30` in a message become links that take everyone there.
- **Different releases.** Set an offset if your copy has a longer intro. You are told when a friend's video has a different length.
- **Full screen** for the couch: larger text, and everything works with the arrow keys.
- **Also:** pause when someone leaves, a mini player, a notification area icon, light and dark appearance, a command list on `Ctrl+K`, and your own server with or without a password.

![Home: start or join a party, and continue where you stopped](docs/home.png)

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
| `Alt+H` | Home |
| `F11` | Full screen |
| `Ctrl+K` | All commands |
| `Ctrl+,` | Settings |

## How it works

The app is a companion to an unmodified player. It controls MPC-HC through its remote-control API (`WM_COPYDATA`), and VLC through its web interface, which it opens on your PC only and with a random password. It meets your friends on a [Syncplay](https://syncplay.pl) server. Official Syncplay users can join too, using the party code as their room name.

- **Shared with the server and the party:** your display name, the party code, the length of your video, your position, whether you are paused, whether you are ready, and your chat messages. With posters turned on, also the film's public IMDb number. The server also sees your IP address.
- **Only if you share a download link:** that link, the file's name, its size and its checksum, for as long as you have the video open.
- **Sent to the film catalogue** ([Cinemeta](https://www.stremio.com/), no account) with posters turned on: the title guessed from the file name, if it looks like a film or an episode, and what you type when you search. Never the file name itself. The catalogue and its picture server see your IP address.
- **Never shared:** the video, its location, or your history.

Nothing is downloaded from a friend's link until you agree. The app shows the site first, because that site will see your IP address.

The default server is Syncplay's public one, `syncplay.pl:8999`. To use your own, run a [Syncplay server](https://syncplay.pl/guide/server/) and enter its address in Settings. A server password is only sent over an encrypted connection, so a server with a password needs TLS set up.

Settings and history are kept in `%APPDATA%\mpc-hc-watch-party`. The server password in it is encrypted for your Windows account. Film details and the window's own files are in `%LOCALAPPDATA%\mpc-hc-watch-party` and can be deleted at any time.

## Build

You need 64-bit Windows 10 or 11, [Rust](https://rustup.rs) and the Visual Studio C++ build tools. The window uses WebView2, which is part of Windows 11.

```
cargo test
cargo build --release
```

The program is then `target\release\watch-party.exe`. The interface is plain HTML, CSS and JavaScript in `ui/`, built into the program.

## Contributing

Ideas, bug reports and pull requests are welcome in [Issues](https://github.com/electr0x0/watch-party/issues). A good place to start is another player, such as mpv or MPC-BE: players live in `src/player/`, next to VLC and MPC-HC. The sync rules in `src/party.rs` have tests that run without a player.

## License

[MIT](LICENSE). The pictures show open films by the Blender Foundation and Blender Studio (Big Buck Bunny, Sintel, Tears of Steel, Cosmos Laundromat), CC BY.
