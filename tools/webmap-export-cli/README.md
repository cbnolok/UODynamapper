# Web map export

`webmap-export-cli` turns a facet (one of the game's maps), or a part of it, into a web map: WebP tiles and a Leaflet page
that work offline. Dynamapper draws the pictures without showing them; this tool plans the work, cuts the tiles and
builds the page.

You need Dynamapper and a folder with its [converted packages](../udd-conv-gui/README.md). Dynamapper draws from the
folder of its own settings, not from `--packages`: set `udd_path` to the full path of that same folder first
([where](../../docs/USER_GUIDE.md#settings-and-files)).

## Export a region

Try a small region first. This one is part of Britain: 4 pictures, zoom levels 0 to 9.

```sh
webmap-export-cli plan --out /abs/path/britain --packages /abs/path/uddp --region 1400,1600,1500,1700
webmap-export-cli run --out /abs/path/britain --renderer /abs/path/dynamapper
```

Then open `/abs/path/britain/index.html`. The page shows the map coordinates under the pointer.

Leave out `--region` for the whole facet. Facet 0 is 1,815 pictures and about 10 GB of files in Classic art, and takes
an hour or more.

When a run is interrupted, start the same `run` again: it continues with the missing pictures. Keep the packages
unchanged until it is done. To change an option of the plan, start over in a new folder.

## Commands

| Command | What it does |
| --- | --- |
| `plan` | Creates the output folder and its plan |
| `run` | Has the missing pictures drawn, cuts the tiles, then builds the lower zoom levels and the page |
| `pyramid` | Builds the lower zoom levels again. Every picture must be done |
| `viewer` | Writes `index.html` and the Leaflet files again |
| `pilot` | For development, Unix only: takes four overlapping screenshots through the control socket of a running Dynamapper and writes to `pilot-report.toml` whether they agree |

Options of `plan`:

| Option | Default | Meaning |
| --- | --- | --- |
| `--out` | required | Absolute path of a new folder |
| `--packages` | required | Folder with the converted packages |
| `--facet` | `0` | Map number |
| `--texture-source` | `cc` | `cc` for Classic art, `ec` for Enhanced art |
| `--region` | whole facet | Map tiles `x0,y0,x1,y1`; the end is not included |
| `--quality` | `85` | WebP quality |
| `--method` | `4` | WebP effort, up to 6: smaller files, more time |
| `--sharp-yuv` | `true` | Sharper colour edges |

Options of `run`:

| Option | Meaning |
| --- | --- |
| `--renderer` | The `dynamapper` program to start. Without it, the tool prints the path of a job file and waits: start Dynamapper yourself with the environment variable `DYNAMAPPER_EXPORT_JOB` set to that path |
| `--renderer-arg` | An argument for that program; repeat for more |
| `--frames-only` | Stops before the lower zoom levels and the page |

## What the map shows

- `cc` uses the Classic style, `ec` the UOD-Painterly style, both in afternoon light. Dynamapper's own shading settings
  (`land.toml`) change the result.
- The land, the statics and the water are drawn. The player, light sources, item animation, overlays and scene files are
  off, and caves stay hidden.
- The coordinates assume ground at height 0, so they are a little off on hills.
- With `ec`, water reflections can differ where two pictures meet.
- The tiles show Electronic Arts' artwork. Consider that before you publish them.

## Output

| Path | Contents |
| --- | --- |
| `index.html`, `leaflet/` | The page |
| `tiles/{z}/{x}/{y}.webp`, `tiles/empty.webp` | The tiles, 512 pixels a side. Fully black ones are left out |
| `state/`, `spool/`, `job.toml` | Working files. The page does not need them |
