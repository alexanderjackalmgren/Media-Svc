# Media-Svc

Media-Svc is a private anime hub for your home. Open it from a phone, TV, laptop, or another computer, browse your list, start an episode, and keep watch progress in sync with AniList.

One program is enough. You do not need a separate database or a second website.

## What you can do

Media-Svc talks to your AniList profile.

- See your AniList library: Watching, Planning, and Completed
- Find new titles in Discover, with search, Trending, Popular, Top Rated, and filters
- Open a series, read the synopsis, and play an episode
- Pick up where you left off, and send watch progress back to AniList
- See which of the people you follow have already watched a title
- Share a series with someone you follow, as a private AniList message
- Get a notice when a show you watch has a new episode
- Let more than one person use the same Media-Svc, each with their own AniList account
- Optionally lock a profile with a PIN, and use an authenticator app if you want a way back in
- Open Media-Svc from other devices at home, and from away with Tailscale
- Check for a newer Media-Svc build from the app itself

## Why Media-Svc?

- All your anime in one place
- No need to visit sketchy websites
- Lightweight, runs on micro computers such as a Raspberry Pi, Orange Pi, or mini-PC
- Serves any device with a browser on your local network
- Works over Tailscale
- Can send the video through Tailscale if video sites are blocked on your current network

## What you need

- A computer, mini-PC, or Raspberry Pi that can stay on
- A web browser
- Your own [AniList account](https://anilist.co/login)
- Your own [AniList app key](https://anilist.co/settings/developer)

Each tester needs their own AniList app key. Do not share someone else's Client ID or Client Secret.

## Download and start

Open the [latest Media-Svc release](https://github.com/alexanderjackalmgren/Media-Svc/releases/latest). Download only the zip for your computer:

- Windows: `media-svc-windows-amd64.zip`
- Linux PC: `media-svc-linux-amd64.zip`
- 64-bit Raspberry Pi or Orange Pi: `media-svc-linux-arm64.zip`

The other files on that page are not needed for a normal install. The zip already contains the program and `config.toml`.

If Media-Svc is already installed, leave that folder as it is. Use **If Media-Svc is already installed** below. A new zip is for a first install.

Unzip it into its own folder. Keep `config.toml` in the same folder as the program.

On Windows, open the folder and start `media-svc.exe`. Leave that window open while people are watching.

If you want Media-Svc to keep running on Windows without leaving that window open, use Docker Desktop:

1. Install [Docker Desktop](https://www.docker.com/products/docker-desktop/).
2. Download or clone this project, so the Docker files are on the computer.
3. Open a terminal in the project folder and run:

```powershell
docker compose -f deploy/docker-compose.yml up --build -d
```

Docker then starts Media-Svc in the background, and starts it again when the computer starts, as long as Docker Desktop is set to start with Windows.

On Linux, open a terminal in the unzipped folder and run:

```bash
chmod +x media-svc
./media-svc
```

Then open `http://127.0.0.1:8080` in a browser on the same machine, or the port from `config.toml` if you changed it. Follow the wizard and you will be up and running in minutes.

### If port 8080 is already used

Media-Svc starts on port 8080. If another program on that computer is already using 8080, Media-Svc stops and the setup page does not open. Change the port in a file, then restart Media-Svc.

1. Stop Media-Svc.
   - Windows: close the Media-Svc window, or press **Ctrl+C** in that window.
   - Linux: press **Ctrl+C** in the terminal that started it.
   - Docker: in the project folder, run `docker compose -f deploy/docker-compose.yml stop`.
2. Open `config.toml` in the same folder as the program.
3. Under `[server]`, change the port in `bind_addr`. For example, use `0.0.0.0:8090` instead of `0.0.0.0:8080`.
4. Save the file.
5. If this install uses Docker, also change `deploy/docker-compose.yml` from `"8080:8080"` to the same new port on both sides, for example `"8090:8090"`.
6. Start Media-Svc again.
   - Windows: start `media-svc.exe` again and leave that window open.
   - Linux: run `./media-svc` again.
   - Docker: run `docker compose -f deploy/docker-compose.yml up -d`.
7. Open Media-Svc on the new port, for example `http://127.0.0.1:8090`.

The **Restart Media-Svc** button in setup or Settings only works while the page is open. If 8080 is busy and the page will not open, stop and start the program yourself after saving `config.toml`.

If AniList was already connected, open the AniList developer app and change the return address so it uses the new port. Then copy that same address in Media-Svc if setup or Settings shows the old one.

### If Windows warns you

Windows may say that it protected your PC, because this test build is not signed. Choose **More info**, then **Run anyway**. Only do that for a Media-Svc file you downloaded from the release page above.

![Windows SmartScreen warning](docs/screenshots/00-smartscreen.png)

## First-time setup

If the machine has no screen, or Media-Svc is running in Docker, find that machine's IP address first, then open setup from a phone or another computer.

On Windows, open a terminal and run `ipconfig`. Use the IPv4 address, for example `192.168.1.20`.

On Linux or a Raspberry Pi, run `hostname -I` and use the first address.

Then open `http://THAT-IP:8080` in a browser, for example `http://192.168.1.20:8080`. Use the port from `config.toml` if you changed it.

The first visit opens a welcome page. Press **Let's get started**.

![Welcome page](docs/screenshots/01-welcome.png)

1. Give this install a name, keep the usual port unless you have a reason to change it, and leave **Allow other network devices to connect** on if phones and other devices at home should be able to open it. If the port or network setting changed, press **Restart Media-Svc** before connecting AniList.

![Name and network](docs/screenshots/02-setup-network.png)

2. Create your own AniList app key and connect your AniList account.

![AniList app and account](docs/screenshots/03-setup-anilist.png)

For that step:

1. Open [anilist.co/settings/developer](https://anilist.co/settings/developer) and create a client. The name you give that client is what AniList shows when you authorize. Media-Svc cannot change that name.
2. Copy the return address shown in Media-Svc and paste that exact address into the AniList client, including `http` and the port.
3. Copy the Client ID and Client Secret into Media-Svc. You can open the AniList developer page again later and copy the secret again.
4. Connect AniList. Your Media-Svc profile uses that AniList name. AniList sends you back to the return address, so finish setup there.

Need an AniList account first? Create one, then come back to setup.

3. Choose an optional PIN. You can also bind an authenticator app if you want a way back in later.

![Optional PIN](docs/screenshots/04-setup-pin.png)

A PIN is optional. If you set one, use 4 to 8 digits. **Remember me** appears after you type a PIN, and keeps this browser signed in. If you lose that PIN, choose **Forgot PIN** on the sign-in screen and enter the current 6-digit code from the authenticator app. You can skip both during setup and add them later in Settings.

4. Choose default audio, and the watched percentage that should update AniList. Then press **Finish setup**.

![Defaults and finish](docs/screenshots/05-setup-finish.png)

After that, your library opens.

![Library](docs/screenshots/06-library.png)

Discover is where you look for other titles.

![Discover](docs/screenshots/07-discover.png)

A series page is where you play an episode.

![Series page](docs/screenshots/08-series.png)

![Settings](docs/screenshots/09-settings.png)

If the PIN is forgotten and the authenticator is gone too, the sign-in screen has **Factory reset**. Type `RESET` to confirm. That removes user accounts, PINs, authenticator connections, AniList connections, and local cache and database entries, then opens the first-run welcome page again. The install name and network address stay, so the same home address still opens Media-Svc.

## If Media-Svc is already installed

Keep the existing folder. It already has the program, `config.toml`, and the `data` folder. The AniList connection, PIN, and watch progress stay in that folder.

1. Start Media-Svc if it is not already running, and open the same address you used before.
2. Sign in.
3. If a newer build is ready, the page shows **New update available**. Press **Update now**. You can also open Settings, press **Check for updates**, then **Install update**.
4. Media-Svc downloads the new program, replaces the old program, and restarts. `config.toml` and `data` stay where they are.
5. Open the same address again. If the page does not come back, start the program again.

Leave the existing `config.toml` and `data` folder in place. A normal update replaces only the program.

A Docker install uses the same **Update now** button. Media-Svc saves the new program in the Docker data volume and restarts. The saved list and `config.toml` stay. The first Docker build that includes this update support still needs:

```bash
docker compose -f deploy/docker-compose.yml up --build -d
```

After that, later builds can be installed from the page.

## Watch from other devices at home

After setup, Media-Svc offers a short home name based on the install name, such as `http://living-room:8080`. If that does not work, use `living-room.local:8080`. If a device still cannot open the name, use the numeric address from the setup section above.

Setup and Settings both show the home name, the numeric address, and the AniList return address, each with a Copy button. The restart button is in Settings, under **Server / Advanced**.

Media-Svc opens the firewall for other devices on the same network. If Windows asks for permission, choose Yes.

Some home networks block this. Guest Wi-Fi, and a router setting that keeps devices from talking to each other, can stop a phone or TV from reaching Media-Svc even when the home computer can open it. If that happens, try the main home Wi-Fi, turn off that isolation setting if you control the router, or use the numeric address from a device that is allowed to reach the home computer.

Several people can share one Media-Svc. Each person connects their own AniList account and picks that profile on the sign-in screen.

## Watch when you are away from home

Watching from away needs Tailscale. It lets a phone or laptop reach your home Media-Svc from another network, without opening Media-Svc to the whole internet.

1. Install Tailscale on the home machine that runs Media-Svc.
2. Install Tailscale on the phone or laptop you will watch from, and sign in to the same Tailscale account.
3. Open the Tailscale address of the home machine, usually something like `http://100.x.x.x:8080`.

With normal watching, the video still loads from the video site on the device in your hand. If that network blocks video sites, turn on **Play through Media-Svc** in Settings. The home machine then fetches the video and sends it to you. At home, this also works on the same Wi-Fi. Away from home, Tailscale still has to be on, because the phone or laptop must reach the home machine first.

## Which machine should run it?

These are practical estimates, not lab measurements.

| Machine | A good fit when |
| --- | --- |
| Raspberry Pi Zero 2 W or Pi 3 | One or two people watch in the normal way, and the Wi-Fi signal is solid |
| Orange Pi Zero 2W with 1.5 GB or more | The same light home use, over Wi-Fi |
| Orange Pi Zero 3 with 1.5 GB or more | Light home use, with Wi-Fi and a network cable port |
| Raspberry Pi 4 or Pi 5 | Several people watch at once, or **Play through Media-Svc** is on |
| Orange Pi Zero 3 with 4 GB | The same heavier use, if a Pi is hard to find |
| A used mini-PC, old laptop, or desktop | You want an easy always-on machine with extra room |

Leave about 1 GB of free memory and a little free disk space. While idle, Media-Svc uses roughly 5 to 20 MB of memory. It stores your list, settings, and keys. It does not keep copies of the video files.

A Pi Zero 2 W has less memory and uses 2.4 GHz Wi-Fi only. That is enough for one or two people if the Media-Svc pages load cleanly. Put it where the Wi-Fi signal is good. Use a 64-bit Linux system.

Tiny camera boards with 64 MB of memory, such as the Luckfox Pico Mini and Pico Plus, are too small for Media-Svc.

**Normal watching** is the default. Your phone, TV, or computer loads the video from the video site, so the home machine stays lightly loaded. This is the right default for a small Pi.

**Play through Media-Svc** makes the home machine carry the video. A Pi 4 or Pi 5, ideally plugged in with a network cable, is the better choice for that, especially if more than one person watches at once.

## Files to keep

These files live next to the program, in the `data` folder. Keep them on the machine that runs Media-Svc, and do not put them in Git or share them.

- `media-svc.db` keeps your list, watch progress, and saved sign-in details
- `secrets.key` locks the saved AniList secret, sign-in tokens, and authenticator keys
- `proxy.key` protects video links that Media-Svc hands to the browser

If `secrets.key` is lost, the saved AniList secret and tokens cannot be unlocked. Setup can be done again, and accounts can be connected again.

## If you are building it yourself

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

The program looks for `config.toml` in the folder you start it from. Leave the AniList ID and secret empty there. Setup saves those for you.

The same Docker command above also works on Linux. On Linux you can also install Media-Svc as a background service that starts with the computer:

```bash
sudo useradd --system --home /var/lib/media-svc --shell /usr/sbin/nologin media-svc
sudo install -m 755 target/release/media-svc /usr/local/bin/media-svc
sudo install -d /etc/media-svc
sudo install -m 644 config.toml /etc/media-svc/config.toml
sudo install -m 644 deploy/media-svc.service /etc/systemd/system/media-svc.service
sudo systemctl daemon-reload
sudo systemctl enable --now media-svc
```

After that, the website is on port 8080, or the port in `/etc/media-svc/config.toml`, and the saved data lives in `/var/lib/media-svc`. To change the port later, edit `/etc/media-svc/config.toml`, then run `sudo systemctl restart media-svc`.

## More technical details

Developers can read [docs/API_AND_CONFIG.md](docs/API_AND_CONFIG.md) for the web addresses the program uses and the settings in `config.toml`.

GitHub Actions runs the tests and a release build on each push to `main` and on pull requests.
