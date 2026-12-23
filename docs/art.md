# Art direction

## The idea

**You blinked. I didn't.** The eye saw the window you missed, held it still, and hands it back. So the answer is always drawn as a little window: a dark title bar with how long it was on screen, then "That was" and the name in the biggest type on the page.

## The answer card

The title bar in the app has thin stripes where a window has its buttons. It must not have buttons, even drawn ones, because people try to click them. The banner and the story are pictures, so theirs stay.

The card has two sizes. A short answer gets bigger type, and "How it started" rises into a list of steps, one program under the next, when there are two to four. A long answer, or a name that needs two lines, gets the smaller type and the trail on one line. The command always sits at the bottom. A button with keyboard focus swaps its shadow for a ring, so all four sides show.

The eye is the only character. It is wide awake after a catch, heavy-lidded while nothing has happened, and never scary.

## Palette

| Name | Hex | Used for |
| --- | --- | --- |
| Flash yellow | `#FFD21F` | The stage behind everything |
| Amber | `#D99400` | Hard shadows, the sleepy eyelid, the lines between steps |
| Ink | `#17130F` | Text, outlines, title bars, the list |
| Paper | `#FFF8E4` | The answer card |
| Eye white | `#FFFDF5` | The eye and its glints |
| Ember | `#F2542D` | The iris, and the close button in pictures, nothing else |
| Muted | `#625742` | Quiet text on paper, the title bar stripes |
| Dust | `#B9AD95` | Quiet text on ink |
| Rust | `#9E2F14` | "Not signed" and "Not the one that comes with Windows" warnings, the focus ring |
| Soot | `#30271C` | The selected row |

Text keeps a contrast of at least 4.5:1. Ember is too light for small text on paper.

Shapes are flat, with thick ink outlines and hard shadows offset down and right. No gradients, no blur.

## Type

- **App:** Segoe UI, with Consolas for commands. Both come with Windows.
- **Images:** [Bricolage Grotesque](https://github.com/ateliertriay/bricolage), 800 for names and headlines, 500 and 600 for the rest. Window text in the story uses [JetBrains Mono](https://github.com/JetBrains/JetBrainsMono). Both are under the SIL Open Font License. Text is turned into paths, so no font is needed to view the images.

## Logo

`assets/logo.svg` is the eye and "You Blinked" on a yellow badge. The badge is part of the logo, so it reads on light and dark pages. Do not recolour it, stretch it or set the words in another font. Leave clear space of at least half the eye's width around it.

The icon is the eye on a yellow tile. Lashes appear from 48 px up. The 16 px size is drawn pixel by pixel.

## Motion

Motion means "something was caught", so nothing moves while the app waits.

- On a catch the eye blinks (0.32 s), then glances down at the answer and back (done by 1.2 s). Then the timer stops.
- `assets/story.svg` tells the same story in an 8 second loop: a black window flashes and vanishes, the eye blinks, the answer appears. It holds still for people who ask for reduced motion.
