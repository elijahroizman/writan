# Name model

The training code for `src/lib/nameModel.bin`, the network that names a new document while **Name new documents** is on. It points at the phrase that says what the document is, or says that none does, so it can't make up a word. `crates/office-convert-wasm/src/name.rs` runs it, and `src/lib/autoTitle.ts` says when.

It reads the first 448 words as Markdown. Each word is hashed, whole and in parts, so there's no word list and no list of languages. With that go its place in the line and the document, and whether the line is a heading, bold, in a list or in a table.

`text.py` and `name.rs` read words the same way. If you change one, change the other, train again, and write `same.json` again, which a test in `name.rs` compares.

## Train it again

You need an NVIDIA GPU and about 10 GB of disk. Training takes ten minutes on an RTX 5070 Ti, and preparing the documents about as long. Reading GOV.UK slowly enough takes hours, so the network in the app learned from 18,077 texts read until then. `fetch_gov.py` can be stopped at any time.

In `data/`, put the newest `<language>wikinews-latest-pages-articles.xml.bz2` of Wikinews as `<language>.xml.bz2`, parts 0, 3, 5, 7 and 9 of the synthetic PDFs' text as `pdf-<part>.parquet`, and in `data/school/` the `.json.gz` files of OER Commons and LibreTexts. Then:

```sh
mkdir -p work runs
python fetch_mail.py data/mail-0.jsonl
python fetch_gov.py data/gov.jsonl
python prep.py work/a
python train.py work/a --out runs/a --steps 10000 --hide 0.2
python export.py runs/a ../../../src/lib/nameModel.bin
python same.py runs/a same.json
```

## Measure it

```sh
python testset.py work/a work/tests.json     # documents.txt, and documents kept out of training
python rules.py work/tests.json work/names   # the names to beat
python predict.py runs/a/small.pt work/tests.json work/names-model.json 0.5
python ask.py cloud work/tests.json work/names-cloud.json
python ask.py judge work/tests.json work/names-{model,rule,rule-strict,rule-line,cloud}.json
python compare.py work/tests.json work/names-{model,rule,rule-strict,rule-line,cloud}.json
```

`ask.py` runs Claude Code with your account and sends it the tests, which are all public or made up. Never test with anyone's own documents. What it answers is only for measuring: **don't train on it**, as Anthropic's usage policy doesn't allow that without permission.

## Scores to beat

318 documents in 22 languages, named as the app names them: at 60 words, again at 250, and never with over 80 letters. Claude Opus 5.6 scored each name from 1 to 5 against the text, without knowing whose it was. Good is 4 or 5, and bad is 1 or 2.

| Names | Good | Usable | Bad | None |
| --- | --- | --- | --- | --- |
| The first heading | 14% | 2% | 22% | 62% |
| A heading or bold line the text starts with, unless it's one like “Summary” | 19% | 2% | 7% | 72% |
| The first heading, or a first line that looks like a title | 27% | 4% | 31% | 38% |
| **This network** | **28%** | 7% | **8%** | 57% |
| Claude Sonnet 5.6, as Writan asked it before | 97% | 3% | 0% | 0% |

- It gives 9 points more good names than the second rule (95% range 5 to 14) with about as many bad ones.
- It gives no more good names than the third (1 point, -2 to 5), but 23 points fewer bad ones.
- **On the 24 documents in `documents.txt`, it's no better than the rules:** 7 good names, and 6, 7 and 10 for them. They're of the kinds people write, but few, and Claude Opus 5.6 made them up.

The other 294 were kept out of training, and share less than a third of their text with any document in it. They still come from the same places, and get their titles put on top, or not, by the same code.

A name is given when it's at least 50% sure: `SURE` in `name.rs`, chosen on other documents. What limits it is that a name has to be in the text. Longer training and more of the same data no longer helped.

## Data

None of the data is in this repository or the app. Each document's own title is what the network learns to find, and about a third of the documents get it put on top, as a heading, in bold, as a plain line or on a first slide.

| Data | What it has | License |
| --- | --- | --- |
| [GOV.UK](https://www.gov.uk) | Letters, minutes, notices, speeches, guidance and news | [Open Government Licence v3.0](https://www.nationalarchives.gov.uk/doc/open-government-licence/version/3/) |
| [Sinabis synthetic emails](https://huggingface.co/datasets/sinabis-group/sinabis-10m-synthetic-emails) | Letters, memos and reminders in 29 languages, made up by Gemma, Qwen and DeepSeek | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) |
| [Sinabis synthetic documents](https://huggingface.co/datasets/sinabis-group/sinabis-1m-synthetic-pdf) | Invoices, statements, certificates and reports in 24 languages | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) |
| [Wikinews](https://www.wikinews.org) in German, English, Spanish, Italian, Japanese, Dutch, Polish, Portuguese and Chinese | News written by people | CC BY: [4.0](https://creativecommons.org/licenses/by/4.0/) as the sites say now, and [2.5](https://creativecommons.org/licenses/by/2.5/) in German |
| [LibreTexts](https://huggingface.co/datasets/common-pile/libretexts_filtered) and [OER Commons](https://huggingface.co/datasets/common-pile/oercommons_filtered), from the Common Pile | School and university texts. Only pages under CC BY or in the public domain | CC BY, in the version each page says, and public domain |

**Credits:** contains public sector information licensed under the Open Government Licence v3.0. Synthetic emails and documents by Sinabis GmbH (2026). News by the contributors of Wikinews. Texts by the authors of LibreTexts and OER Commons, collected by the Common Pile.

Left out, and why:

- **French Wikinews and Wikisource** are CC BY-SA, which could reach the network.
- **MeetingBank and CitiLink-Minutes**, sets of minutes, are marked as not for commercial use.
- **arXiv and OpenAlex** have titles and abstracts, which are little like what people write in an editor. OpenAlex also doesn't say who owns each abstract.
- **Résumés:** the large sets found have real people's in them. [A synthetic one](https://huggingface.co/datasets/sukhrobnurali/resume-parsing-vision) has no titles to learn from.
- **Anything Claude answers,** see above. The common headings in `prep.py`, such as “Introduction”, are the only words in there that Claude wrote, as part of the code.

That leaves résumés, shopping lists, private notes and school essays without data of their own. It knows them only by what they share with the rest.
