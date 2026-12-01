# FruityTransfer v1.0

A desktop file transfer utility with **Frutiger Aero** styling.

The idea is simple. Share files with nearby devices on the same network, in a
desktop app with glossy glass, watery blues, and fresh greens. FruityTransfer
uses **FruityUI 1.1.3** and implements the LocalSend v2 protocol so you can send
to and receive from devices running LocalSend.

<p align="center">
  <img src="src/assets/fruitytransfer-screen.png" alt="FruityTransfer Send tab with glass panels for attaching files, finding nearby devices, and sending transfers over a blue-sky and green-grass wallpaper" width="802">
</p>

<p align="center">
  <a href="https://github.com/kapsaloco/FruityTransfer/releases">Downloads &amp; Releases</a>
</p>

Open the app, attach files, and select a nearby device. The recipient reviews
the offer and chooses which files to accept.

## Features

- Automatic discovery on the local network and a **Connect by IP** fallback.
- Native file picker for attaching multiple files before choosing a recipient.
- Encrypted transfers with progress, cancellation, and a summary of the result.
- Incoming approval and an optional PIN. Saved files go to **Downloads**.
- First-time recipient fingerprint confirmation, with an option to confirm every time.

## Usage

1. Connect both devices to the same network and open FruityTransfer or LocalSend.
2. In **Send**, attach your files, select a nearby device, and click **Send files**.
3. If prompted, compare the fingerprint with the recipient through a trusted channel.
4. On the receiving device, review the offer and accept the files you want.
5. If the device doesn’t appear, try **Refresh**, then **Connect by IP** with the
   recipient’s local IPv4 address and port.

## Privacy

Files travel directly between devices over your local network. FruityTransfer
uses no account or cloud relay. Connection preferences, including an incoming
PIN if you set one, are saved on this device along with its TLS identity and
the fingerprints you’ve verified.

## License

Created by George Kapsalakos. FruityTransfer is part of the Fruity Suite and is
licensed under the [MIT License](LICENSE).

[FruityUI](src/styles/fruity/LICENSE) is also MIT-licensed. The
[LocalSend Rust core](src-tauri/vendor/localsend/UPSTREAM.md) is distributed under
the [Apache License 2.0](src-tauri/vendor/localsend/LICENSE).
