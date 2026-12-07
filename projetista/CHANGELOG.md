# Changelog

## 0.3.1

### Changed
- **Professional, map-first interface.** The map fills the window and the tools sit in a side panel, like a GIS application. The look is neutral and compact, with a top bar, no gradients and no emojis.
- **Base maps like the ones used every day:**
  - satellite imagery with road and place names (default, like Google Earth);
  - a street map, a light grey map and terrain.
  The choice is remembered. All are from Esri's public services and need no key.
- **Map viewer:**
  - cursor coordinates in latitude/longitude and UTM;
  - a *Zoom to data* button;
  - a collapsible *Layers* panel whose symbols show lines, areas and points;
  - attribute-table popups;
  - Google Earth-style labels;
  - labelled UTM-zone pins when the location must be chosen.

## 0.3.0

First public release, under GPL-3.0-or-later.

### Added
- **Automatic location** of drawings without coordinates. In order, it uses:
  - AutoCAD `GEODATA`;
  - datum, zone, central meridian and EPSG written in the drawing;
  - E/N and lat/lon labels or block attributes, as control points;
  - addresses and postal codes in the drawing or the file name;
  - recent projects and the computer's time zone.
  It asks the user only when all of these fail. A *"How it was located"* report shows every attempt.
- **Interactive adjustment** of the converted drawing on the map: drag, arrow-key nudges, rotation, scale and point matching.
- **KMZ editor and viewer**:
  - recolour, rename and hide folders;
  - icons, line widths, fill opacity and label fields;
  - a legend image packed into the KMZ;
  - Douglas–Peucker simplification, coordinate precision, field and description removal;
  - before/after statistics.
- **Built-in map viewer** after every tool, with streets/satellite backgrounds, a legend and folder toggles.
- **English and Brazilian Portuguese** interface, switchable at any time.
- Drop a file anywhere in the window and it opens in the right tool.
- Address autocomplete.
- A Quit button.
- A status badge for the DWG converter, and automatic detection of ODA File Converter install folders.
- `edit-kmz` command. `--offline` option for `cad-to-kmz`.
- Leaflet is bundled, so the viewer works without a CDN.

### Changed
- Code, commands, rules files and documentation are in English. Older Portuguese rules files are still accepted.
- The KMZ reader now resolves `Style`, `StyleMap` and inline styles, keeps nested folders and reads the geometry of lines and polygons with holes.
- The presentation placeholder `{{total_items}}` replaces `{{total_itens}}`; the old name still works.

## 0.2.0
- SAD69 and Córrego Alegre datums.
- Graphical interface in the browser.

## 0.1.0
- DWG/DXF → KMZ with georeferencing by address, the rules mapper, PowerPoint generation, and everyday tools.
