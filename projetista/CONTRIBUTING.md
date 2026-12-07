# Contributing to Projetista

Thank you for helping! Projetista is a tool *for* network designers, so feedback from people who use it daily matters most.

## Reporting a problem

Open an issue with:

- what you did, what you expected and what happened;
- the version (`projetista --version`) and your operating system;
- for a drawing in the wrong place: the *"How it was located"* steps (copy them from the panel), and if possible a small DXF that shows the problem.
  **Remove anything confidential** first: client names, addresses, real coordinates if needed.

## Development

```sh
cd projetista
cargo run                     # opens the interface (http://127.0.0.1:7878)
cargo test                    # unit tests
cargo fmt                     # formatting
cargo clippy --all-targets -- -D warnings
```

The interface is plain HTML/CSS/JS in `src/ui/`, embedded into the binary at build time. There is no Node toolchain or bundler.
After you change it, run `cargo run` again and reload the page.

### Browser test

```sh
cargo run -- ui --no-browser &
node tests/e2e/ui.js                       # needs Playwright with Chromium
node tests/e2e/ui.js http://127.0.0.1:7878 shots/   # also saves screenshots
```

## Guidelines

- **Keep it simple for non-technical users.** Ask for input only when nothing automatic works, and explain errors in plain words with a suggested action.
- **Texts:**
  - every text in the interface goes in `src/ui/i18n.js`, in **both** `en` and `pt`;
  - server errors that the interface shows start with a code (`ADDRESS_NOT_FOUND: …`) and have a matching `err.CODE` translation;
  - steps of the location pipeline have a `step.key` translation.
- **No new heavy dependencies.** The binary should stay small and start instantly.
- **Tests:** add a unit test for parsing, geodesy and location logic changes. Run the browser test for interface changes.
- Code, comments and commit messages are in English.

## License

By contributing, you agree that your contributions are licensed under the GNU GPL v3.0 or later, the license of this project.
