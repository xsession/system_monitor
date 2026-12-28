# Pictures, clips and diagrams of the docs

| File | Does |
| --- | --- |
| `diagrams.py` | Draws the SVG diagrams of `docs/theory`. Needs only Python |
| `demo.sh` | Runs System Monitor in a sandbox with stand-in programs, so that nothing of your PC shows but its sensors |
| `folders.py` | Fills the stand-in home with files and eight weekly scans |
| `front.py` | Adds example drives and example memory on the graphics cards |
| `scenes.py`, `recorder.py` | Film the dashboard in a headless Firefox with real pointer and keyboard actions |

Pictures need Linux with bubblewrap, gcc, ffmpeg, Firefox and geckodriver, 3 GB on the disk and 7 GB of free RAM.

```sh
cargo build --release
W=/tmp/docs-media                                               # any empty folder
tools/docs-media/folders.py "$W" target/release/system-monitor  # once
tools/docs-media/demo.sh "$W" target/release/system-monitor &
tools/docs-media/front.py web &                                 # serves the pages from web/
geckodriver &
python3 tools/docs-media/scenes.py                              # or some: scenes.py overview memory
```

Wait about five minutes between `demo.sh` and `scenes.py`, so that the graphs have something to show. Start `demo.sh` again before you repeat `memory`, because that scene unloads a model and ends a program. Film `benchmark` after it, when the PC has cooled down. Look at every new picture before you commit it.
