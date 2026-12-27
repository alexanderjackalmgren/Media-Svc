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

Each tester needs their own AniList app key. Do not share someone else's Client ID or Client Secret. Setup shows you where to create the key. AniList shows the secret only once, so copy it then.

Simply download the package for your platform and set it up, follow the wizard and you will be up and running in minutes.

If someone already gave you the finished program, you can skip the build steps later in this page.

## Download and start

Open the [latest Media-Svc release](https://github.com/alexanderjackalmgren/Media-Svc/releases/latest) and download the zip for your computer:

- Windows: `media-svc-windows-amd64.zip`
- A regular Linux PC: `media-svc-linux-amd64.zip`
- A 64-bit Raspberry Pi or Orange Pi: `media-svc-linux-arm64.zip`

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

Then open `http://127.0.0.1:8080` in a browser on the same machine.

### If Windows warns you

Windows may say that it protected your PC, because this test build is not signed. Choose **More info**, then **Run anyway**. Only do that for a Media-Svc file you downloaded from the release page above.

![Windows SmartScreen warning](docs/screenshots/00-smartscreen.png)

## First-time setup

If the machine has no screen, or Media-Svc is running in Docker, find that machine's IP address first, then open setup from a phone or another computer.

On Windows, open a terminal and run `ipconfig`. Use the IPv4 address, for example `192.168.1.20`.

On Linux or a Raspberry Pi, run `hostname -I` and use the first address.

Then open `http://THAT-IP:8080` in a browser, for example `http://192.168.1.20:8080`.

The first visit opens a welcome page. Press **Let's get started**.

![Welcome page](docs/screenshots/01-welcome.png)

1. Give this install a name, keep the usual port unless you have a reason to change it, and leave **Allow other network devices to connect** on if phones and other devices at home should be able to open it.

![Name and network](docs/screenshots/02-setup-network.png)

2. Create your own AniList app key and connect your AniList account.

![AniList app and account](docs/screenshots/03-setup-anilist.png)

3. Choose an optional PIN. You can also bind an authenticator app if you want a way back in later.

![Optional PIN](docs/screenshots/04-setup-pin.png)

4. Choose default audio, and the watched percentage that should update AniList. Then press **Finish setup**.

![Defaults and finish](docs/screenshots/05-setup-finish.png)

After that, your library opens.

![Library](docs/screenshots/06-library.png)

Discover is where you look for titles that are not already on the list you are browsing.

![Discover](docs/screenshots/07-discover.png)

A series page is where you read about a title, change its list status, and play an episode.

![Series page](docs/screenshots/08-series.png)

### Your AniList app key

1. Open [anilist.co/settings/developer](https://anilist.co/settings/developer) and create a client. The name you give that client is what AniList shows when you authorize. Media-Svc cannot change that name.
2. Copy the return address shown in Media-Svc and paste that exact address into the AniList client, including `http` and the port. If setup was opened from another device, this address uses that device's view of Media-Svc.
3. Copy the Client ID and Client Secret from AniList into Media-Svc. Each tester uses their own key. AniList shows the secret only once.
4. Connect AniList. Your Media-Svc profile uses that AniList name. AniList sends you back to the return address, so finish setup there.

Need an AniList account first? Create one, then come back to setup.

A PIN is optional. If you set one, use 4 to 8 digits. **Remember me** appears after you type a PIN, and keeps this browser signed in. An authenticator app is optional. Bind one if you set a PIN and want a way back in later. If you lose that PIN, choose **Forgot PIN** on the sign-in screen and enter the current 6-digit code from the app. You can then set a new PIN, or leave the PIN blank. You can skip both during setup and add them later in Settings.

![Settings](docs/screenshots/09-settings.png)

If the PIN is forgotten and the authenticator is gone too, the sign-in screen has **Factory reset**. Type `RESET` to confirm. That removes user accounts, PINs, authenticator connections, AniList connections, and local cache and database entries, then opens the first-run welcome page again. The install name and network address stay, so the same home address still opens Media-Svc.

## Watch from other devices at home

During setup, turn on **Allow other network devices to connect**. If the port or network setting changed, press **Restart Media-Svc** before connecting AniList. The same restart button is in Settings, under **Server / Advanced**. Media-Svc then offers a short home name based on the install name, such as `http://living-room:8080`. Setup and Settings both show that name, the numeric fallback address, and the AniList return address, each with a Copy button.

Open the home name on a phone, TV, or another computer on the same Wi-Fi. If `living-room:8080` does not work, use `living-room.local:8080` instead. If a device still cannot open the name, use the numeric address, such as `http://192.168.1.20:8080`.

Media-Svc opens the firewall for other devices on the same network. If Windows asks for permission, choose Yes.

Some home networks block this. Guest Wi-Fi, and a router setting that keeps devices from talking to each other, can stop a phone or TV from reaching Media-Svc even when the home computer can open it. If that happens, try the main home Wi-Fi, turn off that isolation setting if you control the router, or use the numeric address from a device that is allowed to reach the home computer.

Several people can share one Media-Svc. Each person connects their own AniList account and picks that profile on the sign-in screen.

## Watch when you are away from home

Watching from away needs Tailscale. It lets a phone or laptop reach your home Media-Svc from another network, without opening Media-Svc to the whole internet. Play through Media-Svc can carry the video after that. It still needs Tailscale, because the phone or laptop must reach the home machine first.

1. Install Tailscale on the home machine that runs Media-Svc.
2. Install Tailscale on the phone or laptop you will watch from, and sign in to the same Tailscale account.
3. Open the Tailscale address of the home machine, usually something like `http://100.x.x.x:8080`.

Opening the Media-Svc page from away is only the first step. With normal watching, the video still loads from the video site on the device in your hand. If that network blocks video sites, turn on **Play through Media-Svc** in Settings. Your browser then only needs to reach Media-Svc over Tailscale, and the home machine carries the video. That uses more of the home connection.

## Which machine should run it?

Media-Svc shows the website and keeps your list. It passes video along as-is. These are practical estimates, not lab measurements.

| Machine | A good fit when |
| --- | --- |
| Raspberry Pi Zero 2 W or Pi 3 | One or two people watch in the normal way, and the Wi-Fi signal is solid |
| Orange Pi Zero 2W with 1.5 GB or more | The same light home use, over Wi-Fi |
| Orange Pi Zero 3 with 1.5 GB or more | Light home use, with Wi-Fi and a network cable port |
| Raspberry Pi 4 or Pi 5 | Several people watch at once, or **Play through Media-Svc** is on |
| Orange Pi Zero 3 with 4 GB | The same heavier use, if a Pi is hard to find |
| A used mini-PC, old laptop, or desktop | You want an easy always-on machine with extra room |

Leave about 1 GB of free memory and a little free disk space. The program itself is light. While idle it uses roughly 5 to 20 MB of memory. It stores your list, settings, and keys. It does not keep copies of the video files.

A Pi Zero 2 W has less memory and uses 2.4 GHz Wi-Fi only. That is enough for one or two people if the Media-Svc pages load cleanly. Put it where the Wi-Fi signal is good. Use a 64-bit Linux system.

Tiny camera boards with 64 MB of memory, such as the Luckfox Pico Mini and Pico Plus, are too small for Media-Svc.

### Two ways of watching

**Normal watching** is the default. Media-Svc shows your library and starts the episode. Your phone, TV, or computer then loads the video from the video site. The home machine stays lightly loaded. This is the right default for a small Pi.

**Play through Media-Svc** is a switch in Settings. It starts off. Turn it on when a network blocks video sites, for example some public Wi-Fi or some connections from outside the house. With the switch on, the home machine downloads the video and sends it to your browser. At home, the browser only needs to reach Media-Svc on the same Wi-Fi. Away from home, Tailscale is necessary, because the phone or laptop must reach the home machine before Media-Svc can send the video. A Pi 4 or Pi 5, ideally plugged in with a network cable, is the better choice for that, especially if more than one person watches at once.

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

Docker is optional. From the project folder:

```bash
docker compose -f deploy/docker-compose.yml up --build
```

Then open `http://127.0.0.1:8080`. Docker keeps the database in its own storage and reads `config.toml` from the project folder.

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
