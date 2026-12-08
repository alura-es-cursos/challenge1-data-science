# Third-party notices

Projetista is licensed under GPL-3.0-or-later. It includes or links to the following third-party components. All of them are under licenses compatible with the GPL-3.0.

## Bundled in the interface

| Component | Version | License | Location |
|---|---|---|---|
| [Leaflet](https://leafletjs.com) | 1.9.4 | BSD-2-Clause | `src/ui/vendor/leaflet/` (license text included there) |
| [Inter](https://rsms.me/inter/) | 4 | SIL Open Font License 1.1 | `src/ui/fonts/inter.woff2` (`LICENSE-Inter.txt`) |
| [JetBrains Mono](https://www.jetbrains.com/lp/mono/) | 2 | SIL Open Font License 1.1 | `src/ui/fonts/jetbrains-mono.woff2` (`LICENSE-JetBrainsMono.txt`) |
| [Lucide](https://lucide.dev) icons | — | ISC | a subset, inlined in `src/ui/icons.js` (license below) |

### Lucide license (ISC)

```
ISC License

Copyright (c) for portions of Lucide are held by Cole Bemis 2013-2022 as part of Feather (MIT).
All other copyright (c) for Lucide are held by Lucide Contributors 2022.

Permission to use, copy, modify, and/or distribute this software for any
purpose with or without fee is hereby granted, provided that the above
copyright notice and this permission notice appear in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES
WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF
MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR
ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN
ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF
OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.
```

Feather, from which part of Lucide comes, is MIT-licensed: Copyright (c) 2013-2017 Cole Bemis.

## Rust crates

These crates are compiled into the binary. Run `cargo tree` for the exact set.

| License | Crates (main ones) |
|---|---|
| MIT OR Apache-2.0 | anyhow, base64, clap, regex, roxmltree, serde, serde_json, ureq, webbrowser, and most of their dependencies |
| MIT | zip, bytes, simd-adler32, strsim |
| Unlicense OR MIT | csv, memchr, aho-corasick |
| Apache-2.0 OR ISC OR MIT | rustls |
| Apache-2.0 AND ISC | ring |
| ISC | rustls-webpki, untrusted |
| CDLA-Permissive-2.0 | webpki-roots (Mozilla's root certificate list) |
| Unicode-3.0 | icu_* (international domain names) |
| BSD-3-Clause | subtle |
| Zlib / Apache-2.0 / BSL-1.0 | miniz_oxide, zlib-rs, zopfli, ryu |

### Desktop app only

| License | Crates (main ones) |
|---|---|
| Apache-2.0 OR MIT | tauri, tauri-build, tauri-plugin-dialog, tauri-plugin-opener, wry, tao, rfd |
| MIT | webkit2gtk and gtk bindings (Linux), webview2-com (Windows), objc2 (macOS) |

The app uses the operating system's web view: Microsoft Edge WebView2 on Windows, WKWebView on macOS and WebKitGTK (LGPL-2.1) on Linux. These are not included in Projetista.

## Online services (not bundled)

- **Address search:** [OpenStreetMap Nominatim](https://nominatim.org). Data © OpenStreetMap contributors, [ODbL](https://www.openstreetmap.org/copyright). Used under the [Nominatim usage policy](https://operations.osmfoundation.org/policies/nominatim/).
- **Map backgrounds:**
  - Esri World Imagery (© Esri, Maxar, Earthstar Geographics and the GIS user community), with the Esri World Transportation and World Boundaries and Places reference layers;
  - Esri World Street Map, World Light Gray Canvas and World Topographic Map (© Esri, HERE, Garmin, OpenStreetMap contributors and the GIS user community).

  These are loaded from Esri's public tile services for on-screen preview only. Their use is subject to [Esri's terms of use](https://www.esri.com/en-us/legal/terms/full-master-agreement).

## External converters (optional, not bundled)

DWG files are converted by tools that the user installs separately:

- ODA File Converter, from the Open Design Alliance, which is freeware under its own terms;
- LibreDWG `dwg2dxf` (GPL-3.0-or-later).

Projetista runs them as separate programs and does not include them.
