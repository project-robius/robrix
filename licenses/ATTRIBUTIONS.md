## Icons

Nearly all icons used in Robrix are obtained from [SVG Repo](https://www.svgrepo.com/). Every icon downloaded from that website is used in accordance with [their licensing terms here](https://www.svgrepo.com/page/licensing/).

We've redrawn most of these icons, including the ones below, in one style: lines of the same width, with rounded ends and corners.


Other icons are individually attributed below, as required.

* Add Wallet by Creative Stall from <a href="https://thenounproject.com/browse/icons/term/add-wallet/" target="_blank" title="Add Wallet Icons">Noun Project</a> (CC BY 3.0)
* The emoji picker's icons (`emoji`, `history`, `hand_wave`, `animal_cat`, `food_pizza`, `vehicle_car`, `sport_soccer`, `lightbulb`, `symbols`, and `flag`) and the text reaction icon (`add_text_reaction`) are from Microsoft's [Fluent UI System Icons](https://github.com/microsoft/fluentui-system-icons) (MIT)
* The reply icon (`reply`) and the bubble tails in the thread icon (`double_chat`) are from [Lucide](https://lucide.dev) (ISC, see [LUCIDE_LICENSE.txt](LUCIDE_LICENSE.txt))


## Data

* The emoji search keywords in `src/shared/emoji_keywords.tsv` are from the [Unicode CLDR](https://cldr.unicode.org/) project's English emoji annotations, used under the [Unicode License v3](https://www.unicode.org/license.txt). Copyright © 1991-2026 Unicode, Inc.
* The last column of that file has Discord's names for each emoji, so that search works the way Discord users expect.


## Code

* Robrix makes JPEG thumbnails with the [`jpeg-encoder`](https://github.com/vstroebel/jpeg-encoder) crate, so this software is based in part on the work of the Independent JPEG Group.
