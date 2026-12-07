# Third-party notices

Projetista is licensed under GPL-3.0-or-later. It includes or links to the following third-party components. All of them are under licenses compatible with the GPL-3.0.

## Bundled in the interface

| Component | Version | License | Location |
|---|---|---|---|
| [Leaflet](https://leafletjs.com) | 1.9.4 | BSD-2-Clause | `src/ui/vendor/leaflet/` (license text included there) |

## Rust crates

These crates are compiled into the binary. Run `cargo tree` for the exact set.

| License | Crates (main ones) |
|---|---|
| MIT OR Apache-2.0 | anyhow, base64, clap, regex, roxmltree, serde, serde_json, tiny_http, ureq, webbrowser, and most of their dependencies |
| MIT | zip, bytes, simd-adler32, strsim |
| Unlicense OR MIT | csv, memchr, aho-corasick |
| Apache-2.0 OR ISC OR MIT | rustls |
| Apache-2.0 AND ISC | ring |
| ISC | rustls-webpki, untrusted |
| CDLA-Permissive-2.0 | webpki-roots (Mozilla's root certificate list) |
| Unicode-3.0 | icu_* (international domain names) |
| BSD-3-Clause | subtle |
| Zlib / Apache-2.0 / BSL-1.0 | miniz_oxide, zlib-rs, zopfli, ryu |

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
