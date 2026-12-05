# Build the book locally

From the repository root, use Python 3, [mdBook 0.4.52](https://github.com/rust-lang/mdBook/releases/tag/v0.4.52) and [lychee 0.21.0](https://github.com/lycheeverse/lychee/releases/tag/lychee-v0.21.0):

```sh
python3 docs/book/generate_status.py
mdbook build docs/book
lychee --offline --include-fragments 'docs/book/book/**/*.html'
```

On Windows, use `python` if that is how Python is installed. Open `docs/book/book/index.html` to read the book. Status chapters are regenerated from the committed `docs/ledger/*.tsv` inventories, which already include decisions from `evidence.tsv`. Make status corrections in the ledger and rebuild the book.

The Pages workflow publishes the checked HTML from `main`. The repository's Pages source is GitHub Actions.
