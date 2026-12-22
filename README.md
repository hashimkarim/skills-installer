# skill-stack

A Rust port of the [skills CLI](https://github.com/vercel-labs/skills): one
program that installs agent skills, with no Node. It takes the same
arguments and leaves the same files, links and lock files, so you can move
between the two in either direction.

It isn't finished. It matches skills 1.11.0 for the commands below and
refuses everything else by name. [docs/parity.md](docs/parity.md) has the
full list of what is ported and what comes next.

```bash
skill-stack add https://github.com/OWNER/REPO/tree/COMMIT -s NAME -g -y
skill-stack add https://github.com/OWNER/REPO/tree/COMMIT -l
skill-stack update NAME -g -y
```

This is an independent project, not made or endorsed by Vercel.

There is another Rust port, [qntx-labs/skill](https://github.com/qntx-labs/skill),
with interactive menus and more commands today. This one aims to match the
skills CLI exactly: its tests give the real tool the same arguments and
compare the results.

`skill-stack` is a placeholder name.

## Working on it

```bash
cargo build && cargo test
node --test tests/offline.test.ts                  # a stand-in GitHub, no network
SKILL_STACK_E2E=1 node --test tests/parity.e2e.ts    # against the real tool and GitHub
```

The last one decides whether something is ported: it gives the same
arguments to both programs, each in a throwaway home folder, and compares
everything they leave behind. The tests need Node 22.20 or newer; the
program doesn't.

## License

[MIT](LICENSE). The skills CLI, which this is ported from, is also MIT:
[LICENSE-skills](LICENSE-skills).
