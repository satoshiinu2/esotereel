# Esotereel

Esotereel is a video editing application with a client-server architecture.

I use AI agents to fix bugs, design prototypes, and write tests.

###### ⚠️ This project is still under active development. Expect breaking changes, frequent API changes, and potential instability. Backward compatibility is not guaranteed.

## Build GUI

```bash
cmake -G Ninja -S . -B build -DCMAKE_BUILD_TYPE=Release && cmake --build build
```

## Run Gui (Test only)

```bash
ESOTEREEL_PLUGIN_DIR="$PWD/plugins" \
ESOTEREEL_WORKING_DIR="$PWD/build/working" \
./build/cmake/esotereel_gui
```

## License

Esotereel is licensed under the GNU General Public License v3.0 (see [LICENSE](LICENSE)).
The contents of `plugins/` are licensed under the BSD 3-Clause License (see [plugins/LICENSE](plugins/LICENSE)).

## TODO

### High Priority
- Export functionality (FFmpeg integration)
- Error handling UI
- Clip split
- Text clip
- Audio
- Media management (relocation, missing files)

### Medium Priority
- Network conflict handling
- Plugin security
- LOD clip view

### Low Priority
- Variable and Formula
- Scripting on editor
- Nested Timeline rendering


See [Clip Properties](docs/architecture/clip-properties.md) for shared property definitions and video transforms.
See [Open Questions](docs/open-questions.md) for detailed specifications.
See [Documentation Style Guide](docs/style-guide.md) for documentation standards.
See [AGENTS.md](AGENTS.md) for AI agent behavior guidelines.
