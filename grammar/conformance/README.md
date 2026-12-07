# Editor conformance fixtures

Two programs every editor plugin is held to, and what the language itself
says about them. They live here, next to the lexer and the formatter that are
the authority, and each plugin keeps a copy.

| File | What it is | Pinned by |
| --- | --- | --- |
| `tokens.sau` | A program holding every kind of token: each keyword, each form of number, string and comment, each operator. | `crates/saule-lexer/tests/editor_tokens.rs` |
| `tokens.txt` | What the lexer makes of `tokens.sau`: one token a line, its kind, a tab, its text. | the same test |
| `indent.sau` | A program laid out exactly as `saule fmt` prints it, covering every construct that changes a line's indent. | `crates/saule-fmt/tests/corpus.rs` |

A plugin's highlighter has to give each token of `tokens.sau` the kind
`tokens.txt` records, and its indent model has to give each line of
`indent.sau` the indent it already has.

## Changing them

After adding a case to `tokens.sau`, record what the lexer says:

```sh
SAULE_BLESS=1 cargo test -p saule-lexer --test editor_tokens
```

After adding a case to `indent.sau`, lay it out with `saule fmt --indent 2`;
the formatter's test fails until the file is what the formatter prints.

Then copy the files to the plugins and run their suites:

| Plugin | Copies | Run |
| --- | --- | --- |
| [saule-vscode](https://github.com/lauriszz123/saule-vscode) | `test/fixtures/tokens.sau`, `tokens.txt`, `indent-conformance.sau` | `npm test` |
| [saule-intellij](https://github.com/lauriszz123/saule-intellij) | `src/test/resources/tokens.sau`, `tokens.txt`, `indent-conformance.sau` | `./gradlew test` |
| [saule-nvim](https://github.com/lauriszz123/saule-nvim) | `tests/fixtures/tokens.sau`, `tokens.txt`, `indent-conformance.sau` | `tests/run.sh` |

The playground's tokenizer reads them in place: `npm run check-mode` in `www/`.
