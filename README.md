# Media-Svc

Media-Svc is a small website that runs on a computer in your home. Open it in a browser on a phone, TV, laptop, or another computer on the same Wi-Fi. From there you can browse your anime list, play episodes, and keep your watch progress in sync with AniList.

One program is enough. You do not need a separate database server or a second website program.

## What you need

- A computer, mini-PC, or Raspberry Pi that can stay on
- A web browser
- An AniList account

First-time setup asks you to create an AniList app key. The setup screens walk you through that.

If you are building Media-Svc yourself from the source files, you also need the Rust tools. If someone already gave you the finished program, you can skip that.

## Which machine should run it?

Media-Svc shows the website and keeps your list. It passes video along as-is. These are practical estimates, not lab measurements.

These machines are a good fit:

| Machine | A good fit when |
| --- | --- |
| Raspberry Pi Zero 2 W or Pi 3 | One or two people watch in the normal way, and the Wi-Fi signal is solid |
| Orange Pi Zero 2W with 1.5 GB or more | The same light home use, over Wi-Fi |
| Orange Pi Zero 3 with 1.5 GB or more | Light home use, with Wi-Fi and a network cable port |
| Raspberry Pi 4 or Pi 5 | Several people watch at once, or **Play through Media-Svc** is on |
| Orange Pi Zero 3 with 4 GB | The same heavier use, if a Pi is hard to find |
| A used mini-PC, old laptop, or desktop | You want an easy always-on machine with extra room |

Leave about 1 GB of free memory and a little free disk space. The program itself is light. While idle it uses roughly 5 to 20 MB of memory. It stores your list, settings, and keys. It does not keep copies of the video files.

A Pi Zero 2 W has less memory and uses 2.4 GHz Wi-Fi only. That is enough for one or two people if the Media-Svc pages load cleanly. Put it where the Wi-Fi signal is good. An Orange Pi Zero 2W also works over Wi-Fi. Choose a Zero 3 if you want to plug in a network cable without an extra adapter.

If you use a Raspberry Pi or Orange Pi, prepare the program on a regular computer and copy it over. Building it on the small board itself takes a long time. Use a 64-bit Linux system.

Tiny camera boards with 64 MB of memory, such as the Luckfox Pico Mini and Pico Plus, are too small for Media-Svc. RISC-V boards need a different build of the program.

### Two ways of watching

**Normal watching** is the default. Media-Svc shows your library and starts the episode. Your phone, TV, or computer then loads the video from the video site. The home machine stays lightly loaded. This is the right default for a small Pi.

**Play through Media-Svc** is a switch in Settings. It starts off. Turn it on when a network blocks video sites, for example some public Wi-Fi or some connections from outside the house. With the switch on, the home machine downloads the video and sends it to your browser. Your browser only needs to reach Media-Svc. The home machine then uses more of its internet connection, because it both receives the video and sends it on. A Pi 4 or Pi 5, ideally plugged in with a network cable, is the better choice for that, especially if more than one person watches at once.

Some videos already pass through Media-Svc even when the switch is off. If playback is going through Media-Svc, choose the stronger machine.

## Start Media-Svc

If you are building it yourself, run this in the project folder.

On Linux or a Raspberry Pi:

```bash
cargo build --release
./target/release/media-svc
```

On Windows:

```powershell
cargo build --release
.\target\release\media-svc.exe
```

Leave that window open while people are watching. Then open `http://127.0.0.1:8080` in a browser on the same machine.

The program looks for `config.toml` in the folder you start it from. That file holds the video-site addresses. Leave the AniList ID and secret empty there. Setup saves those for you.

## First-time setup

The first visit opens a welcome page. Press **Let's get started** to begin a short setup.

1. Give this install a name, keep the usual port unless you have a reason to change it, and choose whether phones and other devices on your Wi-Fi may connect.
2. Create an AniList app key and connect your AniList account.
3. Choose an optional PIN and, if you want, bind an authenticator app.
4. Choose default audio, and the watched percentage that should update AniList.

For the AniList step:

1. Open [anilist.co/settings/developer](https://anilist.co/settings/developer) and create a client.
2. Copy the return address shown in Media-Svc and paste that exact address into the AniList client, including `http` and the port. If setup was opened from another device, this address uses that device's view of Media-Svc, not `127.0.0.1`.
3. Copy the Client ID and Client Secret from AniList into Media-Svc. AniList shows the secret only once. The name you give the AniList client is what the authorize page shows.
4. Connect AniList. Your Media-Svc profile uses that AniList name. AniList sends you back to the return address, so finish setup there.

Need an AniList account first? Create one, then come back to setup.

A PIN is optional. If you set one, use 4 to 8 digits. **Remember me** keeps this browser signed in. An authenticator app is optional. Bind one if you set a PIN and want a way back in later. If you lose that PIN, choose **Forgot PIN** on the sign-in screen and enter the current 6-digit code from the app. You can then set a new PIN, or leave the PIN blank. You can skip both during setup and add them later in Settings.

If the PIN is forgotten and the authenticator is gone too, the sign-in screen has **Factory reset**. Type `RESET` to confirm. That removes user accounts, PINs, authenticator connections, AniList connections, and local cache and database entries, then opens the first-run welcome page again. The install name and network address stay, so the same home address still opens Media-Svc.

## Watch from other devices at home

During setup, turn on **Allow other network devices to connect**. If the port or network setting changed, press **Restart Media-Svc** before connecting AniList. The same restart button is in Settings, under **Server / Advanced**. Media-Svc then offers a short home name based on the install name, such as `http://jacksmedia:8080`. Setup and Settings both show that name, the numeric fallback address, and the AniList return address, each with a Copy button.

Open the home name on a phone, TV, or another computer on the same Wi-Fi. If `jacksmedia:8080` does not work, use `jacksmedia.local:8080` instead. If a device still cannot open the name, use the numeric address, such as `http://192.168.1.20:8080`.

Media-Svc opens the firewall for other devices on the same network. If Windows asks for permission, choose Yes. Other devices need the website port, usually 8080, and the home name needs LAN discovery.

Several people can share one Media-Svc. Each person connects their own AniList account and picks that profile on the sign-in screen.

## Watch when you are away from home

Tailscale is optional. It lets a phone or laptop reach your home Media-Svc from another network. Install Tailscale on the home machine and on the device you are watching from, then open the Tailscale address of the home machine.

Opening the Media-Svc page from away is only the first step. With normal watching, the video still loads from the video site on the device in your hand. If that network blocks video sites, turn on **Play through Media-Svc** in Settings. Your browser then only needs to reach Media-Svc, and the home machine carries the video. That uses more of the home connection, as described above.

## Files to keep

These files live next to the program, in the `data` folder. Keep them on the machine that runs Media-Svc, and do not put them in Git or share them.

- `media-svc.db` keeps your list, watch progress, and saved sign-in details
- `secrets.key` locks the saved AniList secret, sign-in tokens, and authenticator keys
- `proxy.key` protects video links that Media-Svc hands to the browser

If `secrets.key` is lost, the saved AniList secret and tokens cannot be unlocked. Setup can be done again, and accounts can be connected again.

## For an always-on Linux computer

Docker is optional. From the project folder:

```bash
docker compose -f deploy/docker-compose.yml up --build
```

Then open `http://127.0.0.1:8080`. Docker keeps the database in its own storage and reads `config.toml` from the project folder.

On a regular PC, Docker can also build the 64-bit ARM version used by a Raspberry Pi or Orange Pi:

```bash
docker buildx build --platform linux/arm64 -f deploy/Dockerfile -t media-svc:arm64 --load .
```

That build can take a long time on a Windows or Intel computer, because the PC is pretending to be the small board. Copy the finished program to the board, or run that image there.

On Linux you can also install Media-Svc as a background service that starts with the computer:

```bash
sudo useradd --system --home /var/lib/media-svc --shell /usr/sbin/nologin media-svc
sudo install -m 755 target/release/media-svc /usr/local/bin/media-svc
sudo install -d /etc/media-svc
sudo install -m 644 config.toml /etc/media-svc/config.toml
sudo install -m 644 deploy/media-svc.service /etc/systemd/system/media-svc.service
sudo systemctl daemon-reload
sudo systemctl enable --now media-svc
```

After that, the website is on port 8080, and the saved data lives in `/var/lib/media-svc`.

## More technical details

Developers can read [docs/API_AND_CONFIG.md](docs/API_AND_CONFIG.md) for the web addresses the program uses and the settings in `config.toml`.

GitHub Actions runs the tests and a release build on each push to `main` and on pull requests.
