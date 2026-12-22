# Themes

RustSuite ships two built-in themes, **light** and **dark**, and reads any number of custom
themes: JSON files that change some or all of the palette's colours and take the rest from the
built-in theme they are based on. Three presets come with the suite, ready to use or to copy.

## Choosing a theme

- **Settings > User interface > Display** lists light, dark, the presets and your own themes. The
  choice shows at once and is kept for the next start. A theme that cannot be used is reported in
  a dialog, and its base (else light) is shown instead.
- The **`ui.theme`** pref in `~/.rustsuite/settings.json` keeps the choice: `"light"`, `"dark"`
  or `"custom:<name>"`, for example `"custom:Solarized Dark"`.
- The **`RUSTSUITE_THEME`** environment variable takes the same values and wins over the pref for
  that run, without changing it:

  ```sh
  RUSTSUITE_THEME="custom:Nord" rustsuite
  ```

When the chosen custom theme is missing or its file is broken, the suite starts with the
theme's base (light when the file does not say) and says which file and which key is wrong.

## Theme files

Your themes live in `~/.rustsuite/themes/`, one `.json` file each (`RUSTSUITE_THEMES` names
another folder). Name the file after the theme: lower case, with every run of characters other
than the letters a to z, digits, `.` and `_` made one `-` ("Solarized Dark" is
`solarized-dark.json`), so a file too broken to give its name is still found by it. Otherwise
the file name is only a label: the suite goes by the `name` inside, and of two files that give
the same name the first by file name is used (the other is not listed until the first is gone).

```json
{
  "name": "Night Shift",
  "base": "dark",
  "author": "You",
  "description": "Warm accents on the dark theme.",
  "colors": {
    "ACCENT": "#E0823D",
    "ACCENT_DARK": "#B9652A",
    "CONTROL": "#3D7CC9"
  }
}
```

| Field | |
|---|---|
| `name` | Required. The name the list shows and `custom:<name>` selects; at most 64 characters. |
| `base` | `"light"` (the default) or `"dark"`. The base gives every colour the file leaves out, and decides whether the theme counts as dark: the mode of the stock widgets, and the few marks the suite draws in fixed light or dark colours. |
| `author`, `description` | Optional text shown beside the theme. |
| `colors` | The colours the theme changes, by key (the table below). |

- A key is a colour's name as the table writes it (`ACCENT_LIGHT`); its lower-case field name
  (`accent_light`) works too. Give each colour once.
- A value is `"#RRGGBB"`, or `"#RRGGBBAA"` with an alpha (`00` clear, `FF` opaque), in either
  case.
- A colour left out takes the base's value, so a theme can be as small as one colour.
- The built-in themes draw a few surfaces in shades of their own rather than in a palette
  colour: the line numbers and their rule, the track of a small switch that is off, the outline
  of an unticked box, the out-of-scope banner, the search field of a message, and the sketches
  on the Repeater's and the Intruder's first page. A theme that sets the colour such a shade
  stands for (`MUTED`, `BORDER`, `TOGGLE_OFF`, `CONTROL_TINT`, `FIELD_BORDER`,
  `ACCENT`, ...) draws the surface in that colour instead, so nothing keeps a colour the theme
  cannot change.
- An unknown field or key, or a value that is not a colour, makes the file unusable: the error
  names the key and what is wrong (`colors.ACCNT: is not a colour of the palette`), and the
  suite shows the base theme instead. So does an empty file, one that is not JSON, and a themes
  folder that cannot be read. It never stops the suite.

Write a theme file in any text editor (UTF-8; a byte order mark is allowed). The suite reads it
again when you choose it, or at the next start.

### Keeping text readable

The suite draws a few things in fixed colours, which a theme should leave room for:

- white text and marks on `ACCENT`, `ACCENT_DARK` (the primary button) and `CONTROL` (ticks,
  switches, selected segments and chips): keep these dark enough for white to read on them;
- the red of insecure-site marks;
- the stock widgets' danger and warning colours, the marks of warning and error dialogs, and the
  blue and red bands of notices;
- the suite's logo.

The presets keep body text at a contrast of at least 4.5:1 with every background it sits on
(the WCAG AA level), secondary text and icons at 3:1 at least, and white at 3:1 at least on the
accent and on switched-on controls.

## Presets

The presets are bundled with the suite (their files are in `crates/rustsuite-ui/themes/`). Each
sets every colour, and a theme of yours with the same name takes its place in the list.

| Name | Base | |
|---|---|---|
| High Contrast | light | Black on white with firm outlines and deeper colours, for the most legible text. |
| Nord | dark | An arctic, north-bluish dark theme after the Nord palette. |
| Solarized Dark | dark | A low-glare dark theme after the Solarized palette, its text a step brighter. |

## Colours

Every key a theme can set, what it colours, and its value in the built-in light and dark themes.
This table is generated from the palette (`PALETTE_ENTRIES` in
`crates/rustsuite-core/src/ui/custom_theme.rs`); a test fails when the two disagree.

<!-- key table: generated from PALETTE_ENTRIES -->

### Page and surfaces

| Key | What it colours | Light | Dark |
|---|---|---|---|
| `BG` | The page: the background of panels, menus, tab bars and scrollbar tracks. | `#FBFBFB` | `#323334` |
| `CONTENT` | Tables, trees, lists, editors and text areas: the content that sits on the page. | `#FFFFFF` | `#2B2B2B` |
| `SURFACE` | Raised surfaces: buttons, toolbars, pills and segmented bars. | `#EEEEEE` | `#424244` |
| `SURFACE_2` | A surface or grey button under the pointer, and code blocks in advisories. | `#E4E4E4` | `#4A4A4D` |
| `SURFACE_3` | A surface or grey button being pressed, and the marks of a disabled ticked control. | `#D8D8D8` | `#525255` |
| `CARD` | Cards and other raised panels that sit on the page. | `#FFFFFF` | `#323334` |
| `HEADER` | Table, list and tree headers. | `#EEEEEE` | `#424244` |
| `CHROME` | Window chrome: the menu bar, the title bar and the status bar. | `#FBFBFB` | `#323334` |

### Text and lines

| Key | What it colours | Light | Dark |
|---|---|---|---|
| `TEXT` | Text, and the marks drawn beside it. | `#2B2B2B` | `#C5C7C8` |
| `MUTED` | Secondary text: hints, notes, captions, placeholders and line numbers. | `#6B6B6B` | `#9EA0A1` |
| `DISABLED_TEXT` | The label of a disabled control: dimmed, but still easy to read. | `#4B4B4B` | `#7D7F81` |
| `TAB_TEXT` | The titles of unselected tabs. | `#2B2B2B` | `#C5C7C8` |
| `TAB_TEXT_ON` | The selected tab's title and headings (bold labels too, in a dark theme). | `#000000` | `#FFFFFF` |
| `ICON` | Strokes of small drawn icons: gears, arrows, help marks, the file chooser's marks. | `#555555` | `#C5C7C8` |
| `BORDER` | Hairlines and outlines: table grids, cards, dividers, menu rules, the rule beside line numbers. | `#DFDFDF` | `#525255` |
| `ERROR_RED` | Error messages in text. | `#CC0000` | `#FF6B68` |

### Accent

| Key | What it colours | Light | Dark |
|---|---|---|---|
| `ACCENT` | The accent: the primary button, the selected tab's underline, links and progress bars. | `#CE422B` | `#E0533A` |
| `ACCENT_DARK` | The accent under the pointer or pressed: primary buttons and links. | `#B53320` | `#CE422B` |
| `ACCENT_LIGHT` | Selection: selected rows, text and menu items. | `#CADAF0` | `#2C5175` |
| `ACCENT_FAINT` | The zebra stripe of tables and lists. | `#FAFAFA` | `#333333` |
| `PILL_BAR` | The bar across the foot of the selected pill tab (Intruder's Positions, Payloads...). | `#E5533B` | `#E0533A` |

### Controls

| Key | What it colours | Light | Dark |
|---|---|---|---|
| `CONTROL` | Switched-on controls: ticks, radios, switches, segments and chips; the focus ring. | `#26639C` | `#26649D` |
| `CONTROL_TINT` | The tint behind a selected card or list row, a drop target and the out-of-scope banner. | `#EAEFF5` | `#323945` |
| `SEGMENT_OFF` | The fill of an unselected segment in a segmented control. | `#DFDFDF` | `#525255` |
| `TOGGLE_OFF` | The track of a switched-off switch. | `#B8BCC2` | `#525255` |
| `FIELD` | The fill of a read-only field. | `#FBFBFB` | `#323334` |
| `FIELD_BG` | The fill of a field or combo box that can be typed in or chosen from. | `#FBFBFB` | `#323334` |
| `FIELD_BORDER` | The outline of a field, combo box, tick box or radio button you can use. | `#C9C9C9` | `#6A6A6C` |
| `BUTTON_BORDER` | The outline of an ordinary (grey) button. | `#DFDFDF` | `#424244` |
| `SCROLL_THUMB` | The scrollbar thumb. | `#DFDFDF` | `#525255` |
| `SCROLL_THUMB_HOVER` | The scrollbar thumb under the pointer. | `#C9C9C9` | `#6A6A6C` |

### Status

| Key | What it colours | Light | Dark |
|---|---|---|---|
| `OK` | Success: a finished task, a running service. | `#3A9A4B` | `#5CC46E` |
| `HIGHLIGHT` | The background of search matches in message views. | `#FFF176` | `#7A6000` |

### Message text

| Key | What it colours | Light | Dark |
|---|---|---|---|
| `CODE_TEXT` | Message text that carries no syntax colour. | `#141414` | `#BABABA` |
| `CODE_NAME` | Header names and JSON keys. | `#000075` | `#D1E8F9` |
| `CODE_PARAM` | Parameter, cookie and attribute names. | `#0000C0` | `#BBCDFF` |
| `CODE_VALUE` | Parameter, cookie and attribute values. | `#A01010` | `#A5C35B` |
| `CODE_TAG` | Markup tag names. | `#B000C0` | `#BBCDFF` |
| `CODE_COMMENT` | Markup comments and declarations. | `#005A00` | `#9EA0A1` |
| `CODE_STRING` | JSON strings. | `#005A00` | `#E9C063` |
| `CODE_NUMBER` | JSON numbers. | `#0B7285` | `#A5C35B` |
| `CODE_START` | A message's start line (no view colours it yet). | `#8A1F1F` | `#D1E8F9` |
| `CODE_KEY` | JSON keys apart from names (no view colours it yet). | `#9A4A0A` | `#BBCDFF` |
| `CURRENT_LINE` | The band behind the line the caret is on. | `#F0F0F0` | `#35383A` |

### Hex view

| Key | What it colours | Light | Dark |
|---|---|---|---|
| `HEX_OFFSET` | The hex view's offset column. | `#888888` | `#A0A0A0` |
| `HEX_ASCII` | The hex view's text column. | `#335588` | `#BBCDFF` |

### Differences

| Key | What it colours | Light | Dark |
|---|---|---|---|
| `DIFF_DELETED` | Comparisons: the background of deleted runs. | `#F7C9C9` | `#6B2B2B` |
| `DIFF_ADDED` | Comparisons: the background of added runs. | `#CBE8CB` | `#2B5B2B` |
| `DIFF_MODIFIED` | Comparisons: the background of modified runs. | `#C7DCF5` | `#2B4566` |

<!-- end of key table -->
