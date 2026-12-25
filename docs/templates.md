# Starter templates

`supermotion init --template NAME --format FRAME` writes a starting composition. Run `supermotion init --list` for the same table from the command line. Each template is 30 fps and sets its frame size from `--format`. `--style NAME` starts it in one of the ten art styles from `stylePresets`; each template has its own default, set by the `const STYLE` line near its top. The reference, with every template's props, is [skills/supermotion/reference/review.md](../skills/supermotion/reference/review.md).

| Template | Length | What it shows |
|---|---|---|
| `blank` | 5 s | A title, six cards, a progress bar and an overlay scene |
| `captions` | 11 s | Timed captions read from an SRT script |
| `explainer` | 14 s | A title, a three-step timeline, a browser with a click and an end screen |
| `chart` | 12 s | Bars that grow in turn, with a stat and an end screen |
| `social` | 14 s | A post, a chat, a notification and a testimonial in the safe margins |
| `product` | 13 s | A logo, a device with a click, a quote and an end screen |
| `podcast` | 16 s | An audiogram from src, or a procedural wave, with karaoke captions |
| `quote` | 7 s | A pull quote that rises word by word, with its author |
| `countdown` | 8 s | A launch countdown ring that turns into a live title |
| `listicle` | 18 s | A top-five list whose rows reveal and fill in turn |
| `news` | 16 s | A channel bug, lower thirds for three stories and a ticker |
| `quiz` | 15 s | A question with a draining timer, then the answer and why |
| `code` | 16 s | A code walkthrough: a morphing listing, a terminal and an outro |
| `changelog` | 14 s | Release notes: a version, dated changes and a call to action |
| `stats` | 14 s | A year in review: three counting numbers and a closing line |
| `bar-race` | 10 s | A race chart whose leaders re-rank as their values cross |
| `lyrics` | 12 s | Kinetic type: lines on hard colour cuts, each with its own motion |
| `event` | 12 s | An invitation with the name, date, place and a QR code |
| `pitch` | 18 s | A five-slide startup deck with push transitions |
| `showreel` | 15.4 s | Fifteen cuts, each with its own transition and backdrop |
| `promo` | 12 s | A sale ad: the discount, the product with old and new price, and a call to shop |
| `listing` | 14 s | A property for sale: photos, price, rooms and who to call |
| `slideshow` | 15 s | Photos with slow zooms, cross-fades, captions and a title |

Every template is meant to render its middle frame in 16:9, 9:16 and 1:1. On 2026-12-25 `supermotion check` reported no errors
for 21 of the 23 templates in all three shapes. `code` and `showreel` report `MOTION_E003` (overlapping text) in all three,
where the listing morphs and the cuts run. Warnings remain in the templates, from transitions, hard colour cuts and held
frames among other things.

## Choosing one

- Explainers and launches: `explainer`, `product`, `countdown`, `event`.
- Data: `chart`, `stats`, `bar-race`.
- Lists and text: `listicle`, `changelog`, `quote`, `lyrics`.
- Audio and talk: `podcast` (give it `src` for a real spectrum), `captions`.
- Social and reels: `social`, `news`, `quiz`, `showreel`.
- Code: `code`.
- Business: `pitch`.
- Ads and photos, one video per data row: `promo`, `listing`, `slideshow`.
