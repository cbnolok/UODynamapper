# Documentation

## Use

- [Quick start](../README.md#quick-start): download, convert your client's files, run.
- [User guide](USER_GUIDE.md): moving around, the windows, what the settings are for, and the files behind them.
- [Keybindings](keybindings.md): every key, and how to change some.
- [Scene files](scene_files.md): place items, houses, boats, creatures, lights and effects over the map from text files.
- [Troubleshooting](USER_TROUBLESHOOTING.md): first-start problems, and how to report a bug.
- [Showcase](SHOWCASE.md): the styles and features in pictures, side by side.

## Convert and edit

- [Tools](../tools/README.md): every tool, with pictures and a link to its guide.
- [Converter](../tools/udd-conv-gui/README.md): make Dynamapper's packages in a window.
- [`udd-cli`](../tools/udd-conv-cli/README.md): make, check and edit packages from the command line.
- [Upscale profiles](../tools/udd-conv-cli/UPSCALE_PROFILES.md): choose upscaling and filters for each kind of picture.
- [Client file editor](../tools/uocf-editor-gui/README.md): open, export and edit the original client files.
- [Web map export](../tools/webmap-export-cli/README.md): turn a region into a zoomable web page.

## Develop

- [Developer setup](DEVELOPER_SETUP.md): build, run and check the program from source.
- [Workspace components](dev_wiki/WORKSPACE_COMPONENTS.md): what each crate and tool does.
- [Asset pipeline](dev_wiki/ASSET_PIPELINE.md): how client files become packages, command by command.
- [UDDP formats](dev_wiki/UDDP_FORMATS.md): the layout of the packages.
- [UOCF library](../lib/uocf/README.md): read and write Ultima Online client files from Rust.
- [Development scripts](../scripts/dev-helpers/README.md): checks, captures and the script control of a running program.
- [Credits](../CREDITS.md): the sources of formats and algorithms.

## For agents and maintainers

Working material: rules, notes and research kept for the work on the code. You do not need it to use the program.

- [AGENTS.md](../AGENTS.md): instructions for coding agents.
- [ENGINEERING.md](../ENGINEERING.md): workspace layout, build commands and coding rules.
- [skills/](../skills/): step-by-step procedures, such as profiling the renderer or comparing captures.
- [agent_notes/](agent_notes/): what past sessions found out, one subject per file.
- [dev_wiki/rendering/](dev_wiki/rendering/): the rules of the render styles, and how land, light and depth work.
- [client_research/](client_research/README.md): what the original clients do, with the scripts that show it.
- [protocol/](protocol/): designs for the network protocol.
- [TODO.md](TODO.md): the remaining work.
- [OPEN_POINTS.md](OPEN_POINTS.md): the questions waiting for the user's decision.
