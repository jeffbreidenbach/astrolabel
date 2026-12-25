# How an Astrolabel chart knows where it is

A white paper on the math and algorithms: hatched cells as radio carriers,
the FFT that finds them, the cyclic position code, the search that finds
your spot, the fountain code that carries a payload, and why each
choice was made. Symbology 0.6.

![Chart cells turned 22.5° as printed](whitepaper/hero.svg)

*Cells around 708 across and 304 down, drawn from the real code and turned
22.5°, as printed. Each cell's hatch runs one of two ways: that is its one
bit. Yellow cells are address cells, in 2 × 2 blocks every 4; the rest are
data cells, which can also carry a payload.*

## Contents

1. [The problem and the plan](#1-the-problem-and-the-plan)
2. [Refresher: the five tools](#2-refresher-the-five-tools)
3. [The printed signal](#3-the-printed-signal)
4. [Finding the carriers with an FFT](#4-finding-the-carriers-with-an-fft)
5. [Following the phase](#5-following-the-phase)
6. [The position code](#6-the-position-code)
7. [Finding our spot on the cyclic codes](#7-finding-our-spot-on-the-cyclic-codes)
8. [Soft reads: from carriers to confidence](#8-soft-reads-from-carriers-to-confidence)
9. [The payload](#9-the-payload)
10. [Why these choices](#10-why-these-choices)
11. [Code map](#11-code-map)
12. [Further reading](#12-further-reading)

## 1. The problem and the plan

A camera sees a few square centimeters of a printed sheet, at an unknown
distance, angle, rotation and perspective, under uneven light. From that
view alone it must say which cells of a 3556 × 4572 chart it is
looking at, to a fraction of a cell, and how the page sits relative to the
camera. This is called a *fix*. Nothing on the page marks a corner or a
center: every part of the chart looks like every other part, apart from
the bits.

The decoder works in five stages. Each is a classic signals idea, and the
rest of this paper takes them in order.

1. **Find the carriers.** A 2-D FFT of the center of the image shows two
   strong peaks: the two hatch gratings. Their frequency gives the cell size
   in pixels; their direction gives the rotation, up to a quarter turn.
2. **Follow the phase.** Each carrier's phase changes smoothly across the
   image. Fitting a projective model to the phase, growing outward from the
   center, gives a map from image pixels to chart coordinates that follows
   perspective.
3. **Read the cells.** With the phase map, the image is demodulated: each
   carrier is summed in phase over each cell. Whichever carrier is stronger
   says which way that cell's hatch runs. The difference is a soft bit with
   a confidence.
4. **Find the address.** The window of soft bits (about 28 × 28 cells) is
   correlated against the position code at every candidate address and
   quarter turn. The best match, and how far it stands above the runner-up,
   give the fix and its confidence.
5. **Read the payload, if any.** Once the position is known, data cells
   that disagree with the position code are the payload's equations. A
   sparse code, decoded by elimination or belief propagation, turns them
   back into a message.

Two fundamental tools carry most of the weight: the FFT (stage 1) and
correlation (stages 3 and 4). Correlation is just "multiply and add". Done
by brute force, stage 4 alone would take billions of them a frame; the
code's structure (section 7) brings that down to a few million.

## 2. Refresher: the five tools

If these are fresh, skip ahead. Everything later uses only these.

### Phasors

A wave $`\cos(2\pi f x + \phi)`$ is the real part of
$`e^{i(2\pi f x + \phi)}`$. Keeping the complex form lets us carry
amplitude and phase together as one number, $`A e^{i\phi}`$. Multiplying a
signal by $`e^{-i 2\pi f x}`$ and summing shifts frequency $`f`$ down to
zero: a component at $`f`$ becomes a constant you can add up, and
everything else spins and averages away. That is *demodulation*, and it is
what a lock-in amplifier or an AM receiver does.

In 2-D, a grating has a frequency *vector* $`\mathbf g = (g_x, g_y)`$ in
cycles per pixel: $`\cos(2\pi\,\mathbf g\cdot\mathbf p + \phi)`$. The
stripes run perpendicular to $`\mathbf g`$, and their spacing is
$`1/|\mathbf g|`$.

### The DFT and the FFT

The discrete Fourier transform of $`N`$ samples is

```math
X[k] = \sum_{n=0}^{N-1} x[n]\, e^{-i 2\pi k n / N}.
```

Each $`X[k]`$ is a correlation of the signal with a phasor at frequency
$`k/N`$ cycles per sample. Done directly that is $`N^2`$ multiply-adds;
the FFT does it in about $`N\log_2 N`$ by splitting even and odd samples
recursively. A 2-D DFT is a 1-D DFT along every row, then along every
column.

A finite window has edges, and edges leak energy into every frequency.
Multiplying by a smooth *Hann window*,
$`w[n] = (1 - \cos(2\pi n/N))/2`$, first tapers the edges and
keeps peaks sharp.

### Correlation, matched filters and z-scores

If a known pattern $`x`$ is buried in noise and we see $`y`$, the best
linear detector is the correlation $`S=\sum y\,x`$: the *matched filter*.
Scoring a pattern at every shift this way costs one multiply-add per
pattern sample per shift; section 7 shows how the code's structure avoids
most of that work.
When the candidate $`x`$ is wrong (a random $`\pm1`$ pattern unrelated to
$`y`$), $`S`$ has mean 0 and variance $`\sum y^2`$. So $`S/\lVert y\rVert`$
is approximately standard normal for wrong candidates: a z-score. A true
match scores far out in the tail.

When you test many wrong candidates, the largest of them grows slowly: the
maximum of $`n`$ standard normals is about $`\sqrt{2\ln n}`$. For 17
million candidates that is about 5.8. Keep that number in mind.

### XOR becomes multiplication

Map a bit $`b`$ to $`\pm1`$ by $`x = (-1)^b`$ (0 → +1, 1 → −1). Then
$`(-1)^{a\oplus b} = (-1)^a(-1)^b`$: XOR of bits is a product of signs. A
pattern built by XORing a column bit and a row bit becomes an outer product
of two $`\pm1`$ vectors, a rank-1 matrix. This one identity makes the
position code separable and its search fast.

### Log-likelihood ratios

For a bit, the log-likelihood ratio of a reading $`y`$ is
$`L = \ln\big(P(y\mid b=0)/P(y\mid b=1)\big)`$. Its sign is the best guess
and its size is the confidence. For independent readings LLRs add, which is
how evidence from several camera frames combines. For a Gaussian reading
$`y = \pm A + \text{noise}(\sigma)`$, $`L = 2Ay/\sigma^2`$: linear in the
reading. For the parity of several bits with LLRs $`L_k`$, the *tanh rule*
gives $`\tanh(L/2) = \prod_k \tanh(L_k/2)`$.

## 3. The printed signal

This section uses the chart's own axes, along its rows and columns of cells,
and its own pixels, before it is scaled and turned for printing. A cell is
16 × 16 px. Hatch lines run diagonally across it, at 45° to the rows, and
repeat every 8 px along a row. (On paper the whole chart is turned, so the
lines come out at 22.5°.) A cell with
h-bit 1 has lines along $`x+y = \text{const}`$; with h-bit 0, along
$`x-y = \text{const}`$.
All lines of one direction sit on one global lattice: a line center
wherever $`(x+y)/8`$ (or $`(x-y)/8`$) is an integer, across the whole
chart. So the hatch is not drawn per cell: it is two endless gratings, and
each cell is a window that shows one or the other.

![A cell of each bit at three tones, before and after the turn](whitepaper/hatch.svg)

*A cell with h-bit 0 beside one with h-bit 1. The direction carries the bit
and the width carries the tone. The blue outlines are not printed.*

Written as phases in cycles,

```math
u_1 = \frac{x+y}{8},\qquad u_2 = \frac{x-y}{8},
```

the two gratings are $`\cos 2\pi u_1`$ and $`\cos 2\pi u_2`$. Their
frequency vectors are $`(1,1)/8`$ and $`(1,-1)/8`$ cycles per px: equal
length $`\sqrt2/8\approx0.177`$, and perpendicular. The perpendicular line
spacing is $`8/\sqrt2\approx5.66`$ px, so a 16 px cell spans
$`16\cdot\sqrt2/8 = 2\sqrt2\approx2.83`$ periods of its grating.

The bit pattern switches each carrier on and off cell by cell: on–off
keying of two orthogonal carriers. In the spectrum, each carrier is a
strong peak, smeared by sidebands from the cell pattern, much as an AM
station is a carrier with sidebands from the audio.

### Tone without breaking the code

The hatch line's *width* carries the picture's tone, from 1/8 of the period
(a one-pixel staircase) to 3/4 (two white pixels left per row). Width
changes the carrier's amplitude, never its phase or frequency. A dark
region has strong carriers and a light one weak carriers, so the decoder
must judge each cell against its neighbors, not against a fixed threshold.

### Printing at a tilt

By default the whole chart, cells and lines together, is turned 22.5° on the
paper. The two line directions, 45° and 135° in the chart's axes, print at
22.5° and 112.5°. Some laser printers print 45° and 135° lines
unequally, and 45° staircases leave a visible texture. The decoder doesn't
care: it measures the carriers' directions from the image. The default
printed cell is 32 px at 600 dpi, 1.355 mm, which an ordinary camera held by
hand reads.

## 4. Finding the carriers with an FFT

The decoder takes the central $`N\times N`$ square of the image, with
$`N`$ a power of two (256 by default), subtracts the mean, multiplies by a
2-D Hann window, and takes a 2-D FFT. The power spectrum
$`|X[k_x,k_y]|^2`$ shows the two carriers as bright points, each with its
mirror image through the origin (a real image's spectrum is
conjugate-symmetric).

![Sketch of the power spectrum](whitepaper/spectrum.svg)

*Schematic. The search ring runs from cells of 64 px down to just under the
sampling limit; only half the plane is searched, since the other half
mirrors it.*

### The search

Only frequencies between $`2\sqrt2/64`$ cycles per pixel (cells of 64 px)
and 0.47 (just under the Nyquist limit of 0.5) are considered. Since a cell
spans $`2\sqrt2`$ carrier periods, the upper limit means a cell must cover
at least $`2\sqrt2/0.47\approx6`$ pixels for the decoder to work at all.

A picture's power falls steeply with frequency, so by raw power its coarse
structure (a window grid, a tree trunk, a firework's streaks) can outshine
the carriers. Each bin is therefore scored against the median power at its
own radius: the carriers are sharp spikes far above their radius's typical
level, a picture's power is broad. The best-scoring bin is carrier 1;
carrier 2 is the best of similar radius in a clearly different direction
(loosely, since perspective makes the two unequal and not quite
perpendicular). Both must score at least 40, or there is no chart in view.

The chart has other peaks that score well too: the grid where the hatch
lines cross, at the carriers' sum and difference ($`\sqrt2`$ farther out),
the cell grid at half the carriers' frequency, and harmonics at double. So
the pair found is checked against its relatives (the pair itself, half its
sum and difference, its halves and its doubles), and of those whose peaks
both score at least 40, the one with the most raw power is the carriers:
whatever else is in view, the carriers carry most of the chart's power.
Each carrier is refined below one bin by a parabola through the log power: a
windowed peak is close to Gaussian, whose log is exactly a parabola. The
pair is labeled to keep handedness ($`g_1\times g_2<0`$, as for
$`(1,1)\times(1,-1)`$), so the decoder never reads a mirror image.

The cell size in image pixels follows at once:

```math
\text{cell}_\text{px} = \frac{4\sqrt2}{|\mathbf g_1|+|\mathbf g_2|}.
```

The directions give the rotation up to a quarter turn: turning the page 90°
swaps the two carriers, and nothing in the spectrum can tell. The quarter
turn is resolved later by the code itself.

## 5. Following the phase

The FFT gives one average frequency for the center of the image. Under
perspective, the frequency changes across the image: cells far away are
smaller. What stays exact is the carrier's *phase*. Every point of the page
has known phases $`(u_1,u_2)`$, so measuring phase everywhere would pin
every pixel to the page.

### The phase map

A plane seen by a pinhole camera is related to the image by a homography
(a projective map). The phases are linear functions of page coordinates, so
in the image they are a projective function of the pixel position. In
normalized pixel coordinates $`\mathbf q = (\mathbf p - \mathbf c)/s`$:

```math
\begin{pmatrix}U_1\\U_2\\W\end{pmatrix} = M\begin{pmatrix}q_x\\q_y\\1\end{pmatrix},\qquad u_1 = U_1/W,\quad u_2 = U_2/W.
```

$`M`$ has 8 free numbers (fix $`M_{33}=1`$). The shared denominator $`W`$
is what makes the two carriers bend together, as a plane under perspective
must. The first guess is affine, straight from the carrier frequencies:
$`u_k \approx \mathbf g_k\cdot\mathbf p`$.

### Demodulating in blocks

With a provisional map, every pixel value $`v`$ (mean removed) is
multiplied by $`e^{-i2\pi u_1}`$ and by $`e^{-i2\pi u_2}`$ at that pixel's
predicted phases, and the products are summed over 4 × 4 px blocks of the
chart:

```math
z_k(\text{block}) = \sum_{\text{pixels}} v\, e^{-i 2\pi u_k(\mathbf p)}.
```

If the map is right, a carrier present in the block adds up in phase:
$`z_k`$ is a large real number. If the map is slightly off, $`z_k`$ points
along the residual phase error. If the carrier is absent, $`z_k`$ is small
noise. This is synchronous detection, exactly as in a radio, except that
the "time" axis is the page.

### Refining by least squares

For each cell, the stronger carrier's residual phase $`\arg z_k/2\pi`$ is a
measurement of the true phase at that cell's pixel centroid. The target
phase is the predicted phase plus the residual, $`t`$, and the projective
equation $`u_k = U_k/W`$ becomes linear when multiplied out:

```math
M_{k1}q_x + M_{k2}q_y + M_{k3} - t\,(M_{31}q_x + M_{32}q_y) = t.
```

Every usable cell gives one such equation, weighted by its carrier's
squared amplitude, and an 8 × 8 normal-equation solve updates $`M`$.

A residual phase is known only modulo one cycle, and far from the center
the error can exceed half a cycle. So residuals are *unwrapped* from the
center outward, each shifted by whole cycles to agree with its
already-unwrapped neighbors: phase changes little from cell to cell.

The fit grows in rings: radius 4 cells (affine), then 7, 12, 20 and 40
cells (projective). A camera tilted 30° bends phases beyond what an affine
map can follow within about 8 cells, which is why the projective terms
start early.

### From phases to cells

Phases give chart pixels by inverting the two definitions:

```math
X = 4(u_1+u_2),\qquad Y = 4(u_1-u_2).
```

But phases only repeat every hatch period, and a period shifts the chart by
(4, 4) or (4, −4) px, not a whole 16 px cell. So eight different cell
grids, offset by multiples of 4 px, are consistent with the phases. For
each, the decoder sums the blocks into 16 × 16 px cells and computes each
cell's

```math
s = \frac{\mathrm{Re}\, z_1 - \mathrm{Re}\, z_2}{n_\text{px}}.
```

On the right grid every cell lies wholly on one grating, so $`|s|`$ is
large; on a wrong grid many cells straddle two cells' gratings and $`s`$
shrinks. The grid with the largest mean $`s^2`$ wins.

The imaginary parts carry no signal once the map is right, so they are a
free measure of noise. Only whole cells count: a cell
with under 80% of the pixels a whole cell gets (cut by the image edge or
beyond the fit's reach) is left out, both in choosing the grid and in the
window. Large outliers (glare, scratches) are clipped at three times the
median $`|s|`$.

Last, the reads are *centered*: their mean is subtracted. A bias toward one
carrier over the whole window (lines of one direction printed wider, a
camera or lens that favors one) adds the same to every cell and only blurs
the scores. The code's bits are balanced, so the true mean is near zero. Centering helps
most where few cells count, as when only the address cells do.

The result is a window of about 28 × 28 soft bits around the image center,
positive for h-bit 1, and a lattice map from cells to pixels.

## 6. The position code

Each cell's bit comes from two cyclic binary sequences, $`h_x`$ for
columns and $`h_y`$ for rows, plus a small 2-D mask:

```math
h(i,j) = h_x[i]\;\oplus\;h_y[j]\;\oplus\;\text{mask}(i \bmod 28,\; j \bmod 36).
```

![Column bits, row bits and the mask, XORed into the chart's bits](whitepaper/code.svg)

*One whole mask, the 28 × 36 cells from 700 across and 288 down, drawn from
the real code; black is 1. Neighboring rows of the column bits differ, as do
neighboring columns of the row bits, because the code is interleaved, as
explained below.*

The two sequences say where you are. The mask makes the chart look like even
texture and tells the decoder where to begin. All three come from short
strings of bits read by formula, so a few numbers make the whole chart, and
the distance between any two places on it can be worked out exactly. This
section builds it up step by step.

### Step 1: a string that never looks like itself

Start with a *shift register*: 7 bits in a row. At each step it puts out the
bit at one end, moves the rest along, and fills the gap with the XOR of a few
of its own bits. Wired right, it passes through every pattern of 7 bits
except all zeros before it repeats. Its output is a string of
$`L=2^7-1=127`$ bits, repeating forever, with three useful properties:

- **Every window is unique.** Any 7 bits in a row occur at just one place in
  the string.
- **It is balanced.** 64 ones and 63 zeros.
- **XOR it with a shifted copy of itself, and you get the same string back**,
  from another starting point.

![A string, the same string shifted, and their XOR, which is the string again](whitepaper/string.svg)

*The chart's column string. The third row is the first, moved along.*

The third property is the one that matters. Two places on the chart are told
apart by the bits in which they differ, and those are the XOR of the string
with a shifted copy of itself. So the differences are never few by bad luck.
They are the string again: balanced, whichever two places you compare. And
since the string has only 127 starting points, there are only 127 ways two
places can differ along an axis, few enough to check every one.

The chart uses one such string for columns and another, wired differently,
for rows.

### Step 2: two bits per column

Each column has two bits of its own, not one: together they are its
*symbol*. Even rows show the first bit and odd rows the second, so two
different patterns alternate down the page. For columns 708 to 713:

| Column | 708 | 709 | 710 | 711 | 712 | 713 |
|---|---|---|---|---|---|---|
| Symbol | 11 | 10 | 01 | 10 | 00 | 10 |
| Even rows show | 1 | 1 | 0 | 1 | 0 | 1 |
| Odd rows show | 1 | 0 | 1 | 0 | 0 | 0 |

Rows work the same way, with symbols of their own: even columns show a
row's first bit and odd columns its second. Column $`i`$ uses bit
$`j \bmod 2`$ of its symbol in row $`j`$, and row $`j`$ uses bit
$`i \bmod 2`$ of its symbol in column $`i`$. In $`\pm1`$ form, with
$`a=(-1)^{h_x}`$, $`b=(-1)^{h_y}`$ and $`\mu=(-1)^{\text{mask}}`$,

```math
x(i,j) = a(i,\, j\bmod 2)\;b(j,\, i\bmod 2)\;\mu(i,j).
```

Each column now carries twice the information, so a smaller view is enough to
find the place. The matrix $`a\,b`$ is no longer rank 1 overall, but each of
its four interleave subgrids (even or odd rows by even or odd columns) still
is.

### Step 3: why everything moves in fours

A chart that carries a payload is found by its address cells alone, the 2 × 2
blocks every 4 cells in the figure at the top. So the pattern that matters
repeats every 4 cells, and the code is built to match: it moves one step
along its strings per *block* of 4 cells. Within a block, each of the 4
columns has two bits, and each of those 8 has its own starting point on the
string:

```math
h_x[i,\rho] = \text{string}\big[(\lfloor i/4\rfloor + \text{start}(i \bmod 4,\, \rho)) \bmod 127\big].
```

An address column is then an address column in every block, and the ones a
view can see read runs of consecutive bits from the string, so step 1 holds
for address cells just as it does for all of them. Together, the columns
repeat every $`4\times127=508`$ cells.

The starting points are the only numbers here that no formula gives. Many
sets were tried, and since only 127 differences are possible along each axis,
each set could be checked completely. The chart uses one that keeps the
closest places farthest apart.

### Step 4: a mask, to hide the stripes

An XOR of column bits and row bits is a rank-1 pattern: every row is the same
pattern or its inverse. Printed, it shows as stripes running both ways, like
plaid, a visual artifact that would distract from the picture. A mask, half
ones and half zeros, breaks up that structure so the chart looks like even
texture.

The mask helps the decoder too. Where the view falls on the mask, its
*phase*, gives the address modulo 28 across and 36 down, which cuts the
search 1008-fold. That works only if the mask looks different at every phase,
so it is made of the same kind of string: a register of 6 bits, whose string
is $`2^6-1=63`$ long.

### Step 5: wrapping the mask evenly

The mask is a tile, repeated over the whole chart. How do you lay a
one-dimensional string onto a tile so that it carries on, without a break,
into the next copy on every side?

Again it moves in blocks of 4 × 4 cells. The mask is 7 blocks wide and 9
high. Each block to the right moves 9 steps along the string, and each block
down moves 7:

![The place each block reads on the string of 63, carrying on into the next copy of the mask](whitepaper/wrap.svg)

Seven blocks to the right is $`7\times9=63`$ steps, once around the whole
string and back to the start. Nine blocks down is $`9\times7=63`$ steps, the
same. So there is no edge where one copy meets the next: the string runs
straight through. That is what *wrapping evenly* means, and it takes two
things. The string's length must be the product of the two sides,
$`63=7\times9`$, so that every place on the string is used exactly once. And
7 and 9 must share no factor, or some places would be used twice and others
never.

It matters because step 1 now holds for the mask in every direction. Shift
the mask by any number of whole blocks and XOR it with itself, and the
result is the string again, balanced: half the cells differ, for every
shift, across the edges too.

**Within a block**, the 16 cells read the string from 16 starting points.
Number them $`r = 0`$ to 15 along the rows; cell $`r`$ starts at $`r^2`$:

```math
\text{mask}(i,j) = \text{string}\big[(9\lfloor i/4\rfloor + 7\lfloor j/4\rfloor + r^2) \bmod 63\big],\qquad r = i \bmod 4 + 4\,(j \bmod 4).
```

Why squares? Even steps would undo the work. If the starts grew by a fixed
amount per cell across and another per cell down, some shift of the mask
would line up 12 of the 16 cells of every block with themselves, whatever the
two amounts, and the mask would look three-quarters the same at two phases.
Squares grow unevenly, so what lines up one pair of cells doesn't line up the
others: no shift lines up more than 2 of the 16.

### Step 6: a chart with no seam

Each piece of the pattern now repeats at its own pace:

| Piece | Repeats across | Repeats down |
|---|---|---|
| Columns | every 508 cells | |
| Rows | | every 508 cells |
| Mask | every 28 cells | every 36 cells |

A place on the chart is known by where all of these stand at once, so the
chart can go on until they all start over together:

```math
4\times7\times127 = 3556 \text{ cells across},\qquad 4\times9\times127 = 4572 \text{ cells down}.
```

There, every string is back at its beginning, at the same moment. The right
edge carries on into the left one, and the bottom into the top, exactly as
if there were no edge. That is what *seamless* means: a camera looking across
the edge sees ordinary chart, and every rule in this section holds there too.
At any other size some string would be cut off partway, and views across
that seam would follow different rules.

At the default cell size, the chart is 4.8 × 6.2 m.

### How far apart places are

Two places that differ in only a few cells are easily confused, so the
question to ask of a position code is how close its closest places are. For
this one it can be answered exactly. All of its parts are shift register
strings, so the differences between two places follow a fixed set of rules (a
*linear code*, in the language of error correction), and every pair can be
counted without visiting each one.

Take a view 16 cells across, on a chart whose payload hasn't been read, so
that only its 64 address cells count. These histograms count every pair of
places on the chart, at every quarter turn, whose address cells line up:
66 trillion pairs.

![How many of 64 address cells differ, for every pair of places on the chart](whitepaper/separation.svg)

*Bits picked by coin flips would differ in 32 of the 64 cells on average.*

The bottom one shows the *rivals*: places a whole number of masks away, where
the mask looks just the same and only the columns and rows can tell. Every
place has $`127^2-1=16{,}128`$ of them. **None differs in fewer than 18 of
the 64 cells.** With coin flips, each place could expect about two rivals
closer than that. This is step 1 at work: the differences are always the
string, so there is no unlucky place.

The top one shows all the other places, about 4 million for each. There are
so many that chance has its way with a few: 126 of the 66 trillion pairs
differ in only 6 cells. But these are the places the mask rules out, and it
does so before the search begins (section 7).

On a chart without a payload every cell counts, and a smaller view will do.
In a view 10 cells across, the closest rival differs in 30 of the 100
cells:

![A place on the chart, its closest rival and a usual one](whitepaper/rivals.svg)

A larger view only adds cells. The decoder reads up to 28 × 28, where two
places typically differ in half of nearly 800.

## 7. Finding our spot on the cyclic codes

The decoder has a window of soft reads $`y(c,r)`$, with $`c`$ and $`r`$
the column and row within the window. It wants the address
$`(i_0,j_0)`$ of the window's corner, and the quarter turn. The score of a
candidate is a matched filter:

```math
S(i_0,j_0) = \sum_{r}\sum_{c} y(c,r)\; x(i_0+c,\; j_0+r).
```

There are $`3556\times4572\approx16.3`$ million addresses and 4 turns.
Scoring each directly over 784 cells would take about 51 billion
multiply-adds per frame. The decoder avoids that with one search for every chart, with or
without data cells: a screen of cell pairs finds the mask phase, then a
separable search finds the address.

### Turns

A quarter turn rotates the window and swaps the two hatch directions, which
inverts every bit. So each turn is the same window rotated in index space,
with its sign flipped for odd turns. All four are scored and compete as
candidates.

### Step 1: the mask phase, from pairs of cells

Without knowing $`a`$ or $`b`$, can we still find the mask phase? Take two
cells in the same column, 4 rows apart: two interleave periods, and one
period of the address cells' pattern, so the two are both address cells or
both data cells. They use the same bit of the same column symbol, so
$`a`$ cancels ($`a^2=1`$):

```math
x(i,j)\,x(i,j+4) = b(j,\rho)\,b(j+4,\rho)\;\mu(i,j)\,\mu(i,j+4),\qquad \rho = i\bmod 2.
```

For a fixed pair of rows and a fixed column class $`\rho`$, the $`b`$
factor is the same for every column. So if we guess a mask phase
$`(\alpha,\beta)`$ and undo the mask's product, the sum

```math
G = \sum_{i\equiv\rho} y(i,j)\,y(i,j+4)\;\hat\mu(i,j)\,\hat\mu(i,j+4)
```

adds up coherently at the true phase (every term has the same sign) and
averages out at wrong ones. Squaring removes the unknown sign. Pairs 4
columns apart in a row cancel $`b`$ the same way. Summing $`G^2`$ over all
row pairs, column pairs and classes gives a screen value for every one of
the 1008 phases.

The mask makes this cheap. The product
$`\hat\mu(i,j)\,\hat\mu(i,j+4)`$ is the mask XORed with itself one block
away, which is its own string from another starting point. So a phase only
chooses where on the string of 63 the sum begins, and the decoder computes
one sum per starting point instead of one per phase.

There are two kinds of chart to look for: one where every cell follows the
position code, and one with data cells, where only the address cells do
until the payload is known. Each gets its own screen value. A phase also
says which cells are address cells, so the second counts their pairs alone:
the data cells' pairs, three in four, would only add noise. With so few
pairs left, it takes them 8 and 12 cells apart as well as 4. Both come from
one pass over the pairs.

This step decides most fixes. In a small or noisy view, what usually fails
is finding the mask phase; once it is found, the right address nearly
always wins. A wrong quarter turn leaves no phase that lines the pairs up,
so turns whose best screen value is under half the best of all are dropped
here.

### Step 2: which phases leave a rank-1 pattern

For each kind of chart, the 16 best phases from its screen are checked a
second way. Undo the mask at that phase, keeping every cell or only the
address cells; if the phase is right, what remains is $`a(i)\,b(j)`$ times
noise on each interleave subgrid: a rank-1 matrix. The share of energy in
the best rank-1 fit (six power iterations) ranks them, and the top 4 for
each kind go on.

### Step 3: the separable search

A mask phase fixes the address modulo the mask, leaving
$`3556/28 = 4572/36 = 127`$ choices per axis: 16,129 candidates. With the
mask undone (call the result $`u`$), the score factors:

```math
S(i_0,j_0) = \sum_r b(j_0+r)\;\underbrace{\sum_c u(c,r)\, a(i_0+c)}_{z_r(i_0)}.
```

For each of the 127 values of $`i_0`$, the inner sums $`z_r`$ cost one pass
over the cells. Then each of the 127 values of $`j_0`$ costs one pass over
the rows. That is $`127\cdot784 + 127\cdot127\cdot28\approx550{,}000`$
multiply-adds per phase instead of 12.6 million. (With interleave, $`z`$ is
kept per column class, and the bit of $`b`$ used depends on it.)

### Strength and confidence

Two numbers judge the result, both in units of the noise level
$`\lVert y\rVert = \sqrt{\sum y^2}`$:

| Measure | Definition | Accepted at | Meaning |
|---|---|---|---|
| Strength | $`S_\text{best}/\lVert y\rVert`$ | at least 6.25 | How far the best match stands above what a wrong address scores |
| Confidence | $`(S_\text{best}-S_\text{second})/\lVert y\rVert`$ | at least 1.5 | How far it stands above the best other address |

From the matched-filter refresher, a wrong address scores about
$`N(0,1)`$ in these units, and the best of about 65 million wrong ones
scores about $`\sqrt{2\ln N}=6.0`$. A true match over $`N`$ cells whose reads have mean
$`m`$ and rms $`\rho`$ scores about $`\sqrt N\,m/\rho`$: with 784 cells
and $`m/\rho = 0.7`$, about 20. So a strength threshold of 6.25 sits just
above the luckiest wrong address, and the confidence margin guards against
a close second place, typically a neighboring address that shares most of
the window's cells. The runner-up is taken among the addresses scored
exactly, those of the shortlisted mask phases, not all 65 million, so
confidence reads somewhat higher than a margin over every address would;
the strength floor is the guard that doesn't depend on the shortlist.

### Which kind of chart

The address cells are those with $`i\bmod4<2`$ and $`j\bmod4<2`$: 2 × 2
blocks every 4 cells, a quarter of the chart. Their pattern's period
divides the mask's, so a mask phase also places them. Each kind keeps
its best and runner-up, each in units of the energy of the cells it scored.
On a plain chart, every cell scores about twice as strong as the address
cells alone; on a chart with data cells, the data cells add only noise and
halve the score. The stronger one names the kind of chart, with that
factor of 2 to spare either way, and the fix says which it found. The 2
comes from the strength's form, signal over
$`\sqrt{\text{noise energy}}`$: address cells are a quarter of the cells,
so on a plain chart they carry a quarter of the signal against a quarter of
the noise energy, $`(1/4)/\sqrt{1/4}=1/2`$ as strong as every
cell; on a chart with data cells, every cell carries the same signal as the
address cells against four times their noise energy,
$`1/\sqrt4=1/2`$.

The app keeps the kind the last full search found. The tracked frames
between full searches (below) use it: on a chart with data cells they score
the address cells alone, or, once its payload is read, every cell as
printed. Each full search weighs both kinds again, so the app follows when
the camera moves from one kind of chart to the other.

Once a payload is known, the data cells follow the code as printed. The 16
best addresses are then scored again on every cell against the printed
bits, so the data cells help the fix as much as the address cells do; the
best score left out, rescaled to every cell's noise, bounds the rest.

### Tracking

Between video frames the camera barely moves. Given the last fix, moved on
by how the camera has moved since, the tracked decoder skips the FFT and
the first phase fits, takes the turn from the prior, and scores only
addresses within a small radius of the predicted one. The same acceptance
thresholds apply; if it fails, the full decoder runs.

## 8. Soft reads: from carriers to confidence

Finding the address needs only the sign and rough size of each read.
Reading a payload needs each read as a calibrated log-likelihood ratio,
because the payload decoder weighs cells against each other. The address
cells make this possible: once the fix is known, their true bits are known,
so every frame calibrates itself on them.

### The two-carrier model

The model keeps both carriers' in-phase parts $`u_1, u_2`$ instead of only
their difference. Each cell is normalized by its neighborhood (5 × 5 cells,
itself left out):

- the noise $`\sigma^2`$ is the mean square of the quadrature (imaginary)
  parts, which hold no signal;
- the carrier strength $`A^2`$ is the in-phase mean square less that noise.

Since the hatch width follows the picture's tone, $`A`$ follows it too, and
dividing by $`A`$ makes light and dark regions comparable. In units of
$`A`$, each carrier has a mean where present, a mean where absent, and its
own noise scale, all measured on the frame's address cells (medians, so the
few misread cells barely move them). Blur along one direction fades one
carrier only, so each carrier gets its own numbers. The cell's LLR is the
sum of the two carriers' Gaussian terms, each weighted by its separation
over its noise: a faint cell, a noisy one or one whose carrier has faded
counts for less.

### Confident mistakes

Some reads are simply wrong whatever their apparent confidence: a cell read
from its neighbor, a speck of glare. About 0.3% of cells on camera
recordings. If a share $`\varepsilon`$ of reads are flipped outright, a
read's LLR becomes

```math
\tilde L = \ln\frac{(1-\varepsilon)e^{L}+\varepsilon}{(1-\varepsilon)+\varepsilon e^{L}},
```

which never exceeds $`\ln\big((1-\varepsilon)/\varepsilon\big)`$ either way.
Each frame estimates its own $`\varepsilon`$ from its address cells by
expectation–maximization, with a Jeffreys prior so a clean frame doesn't
claim $`\varepsilon=0`$. The upshot: no single read can outvote many
others, however sure it looks.

Reads at the edge of what a frame verified (past a cut, next to another
puzzle piece, where the phase map drifts) are wrong more often than their
neighbors say. They are kept, since most carry real evidence, but each
5 × 5 block at the edge gets its own rate from its own edge address cells,
pooled toward the frame's edge rate and never below the inside rate.
Dropping them instead cost a third of each frame's cells; keeping them
carries 27–33% more usable information per frame on camera recordings.

### Adding frames

The reader keeps, per cell address, the sum of LLRs from every frame that
saw it, signed so that positive means "agrees with the position code".
Independent frames add, so a cell seen in three frames counts about three
times. Evidence is kept from every frame until the user clears it, wherever
the camera goes, and decoded together, so the pieces of a puzzle add up in any order,
however far apart. Evidence from two payload charts doesn't mix (the CRC
rejects it), so once a payload is read, a fix whose data cells disagree with
it starts a new one, and the old one is set aside until its chart is seen
again.

## 9. The payload

A payload is optional. When present, 25% of cells (the address cells) hold
the position code alone, and every other cell holds

```math
\text{printed bit} = \text{position bit}\;\oplus\;\text{parity of a few message bits}\;\oplus\;\text{scramble}(i,j).
```

The scrambling bit, a hash of the address, makes about half the data cells
disagree with the position code whatever the message, so the decoder can
always tell that there is a payload. Which message bits a cell covers is also
chosen by a hash of its address. So every region of the chart holds
equations about the whole message, any large enough view reads it, and
views add up.

### From cells to equations

For a data cell, let $`A`$ be its summed LLR that it agrees with its
position bit. "Agrees" means scramble ⊕ parity = 0, so the LLR that the
parity is 0 is $`+A`$ if the scrambling bit is 0 and $`-A`$ if it is 1.
Each data cell becomes one soft parity equation. Before decoding, a
likelihood test asks whether the data cells carry a payload at all: under
"payload", each is as likely flipped as not,
$`P(\text{cell}\mid\text{payload})/P(\text{cell}\mid\text{none}) = (1+e^{-A})/2`$.
The log of the product must exceed 10 nats.

### The message

The message is a type, the content, then a CRC-16 of both. The type is an
Elias gamma code of $`n+1`$: a link takes 1 bit, binary bytes 3, UTF-8
text 3, and new types can be added later. A link is https only, with
"https://" left out, and each character in its HPACK Huffman code (5–13
bits; common characters are short). Bytes and text are a gamma-coded count,
then 8 bits each. The short link `https://is.gd/vdSKsH` comes to 97 bits.

### The code: LT cells over a precode

The message is padded with zeros to a *span*: one of 32 lengths per octave,
so padding is at most about 2%. Then a sparse *precode* adds parity bits,
3% of the span plus 16, each message bit joining 3 checks. Message plus
precode are the *intermediate bits*.

Each data cell is the parity of $`d`$ intermediate bits. Its degree $`d`$
is drawn, by a hash of its address, from Shokrollahi's Raptor distribution:
about half the cells have degree 2, 17% degree 3, a few up to 66, averaging
about 6. This is an LT code (Luby transform), the fountain code inside
Raptor codes. Low degrees let decoding start; occasional high degrees make
sure every bit is covered. The precode mends the few intermediate bits no
cell happens to cover well.

### Decoding: two decoders for two sizes

| Span | Decoder | Why |
|---|---|---|
| Under 512 bits | Ordered-statistics decoding (OSD) | Near the best possible at short lengths; cheap enough there |
| 512 bits and up | Belief propagation (BP) | Linear time in the cells; OSD's cubic cost is too much past about 1000 bits |
| 512–1023 bits | OSD if BP fails | A fallback while OSD is still affordable on a phone |

**OSD.** Sort the equations by $`|L|`$, most reliable first. Gaussian
elimination over GF(2) picks the most reliable set of equations that
determine every intermediate bit (the precode's checks count as certain).
Solve, then try flipping each of those equations singly, and in pairs among
the 40 least reliable, keeping the candidate whose violated equations have
the smallest total $`|L|`$. The result is accepted only if it is far
likelier than every other candidate.

**BP.** Messages pass between equations and bits on the code's graph. A bit
sends each equation the sum of LLRs from its other equations; an equation
sends each bit, by the tanh rule, what its other bits imply:

```math
\tanh\frac{m_{c\to v}}{2} = \tanh\frac{L_c}{2}\prod_{v'\ne v}\tanh\frac{m_{v'\to c}}{2}.
```

After each sweep the decoder checks whether the hard decisions parse as a
message with a good CRC.

Either way, a message is accepted only if it also satisfies every check of
the precode. OSD's answers nearly always do, since it takes those checks as
all but certain. BP can stop short: this catches a message it left with a
few scattered wrong bits that happened to pass the CRC.

### Finding the span without a header

Nothing on the chart says how long the message is: a header would cost
cells and could itself be misread. The decoder tries each span the cells
could hold. Under the wrong span, every cell's equation names the wrong
bits, so the equations contradict each other about half the time. For long
spans, cheap consistency checks find the right one before any full decode:
cells of degree 1 and 2 chain bits together, and wherever a chain closes on
itself (or peeling resolves a bit two ways) the equations either agree or
not. Under the right span almost all agree; under a wrong one, half. The
agreement, weighted by reliability, is a z-score, and a z of 6 (about one
false span in $`10^9`$) decodes at once. Short spans
are found by solving each in turn, shortest first: only at the true span
are the equations consistent and the header and CRC valid.

### Capacity

The encoder plans 1.7 equations per bit over every cell of the view; a
frame keeps about three quarters of a view's cells, and the decoder needs
about 1.25 per bit of the cells it keeps.

| Payload | Size | Cells needed |
|---|---|---|
| Short link | 97 bits | $`\lceil1.7\times97/0.75\rceil = 220`$: a view 15 cells across |
| Letter sheet, full | about 1.6 kB | every cell of the sheet |
| Whole chart | about 900 kB | $`3556\times4572\times0.75/1.7/8`$ |

The ceiling on single camera frames is not the code. Frames plateau at
about 84% success whatever the cell count, because some frames have two or
more confidently wrong reads among the cells the decoder trusts most.
Adding frames fixes it: three frames summed read about 93% of the time, and
on a handheld scan of a printed puzzle, 95% of single frames read the link.

## 10. Why these choices

Everything in this section is printed into charts, so changing any of it
means a new symbology version (0.6 now). The decoder can keep improving
within it. Most choices were settled by simulation or by replaying real
camera reads; the judgment calls are marked as such.

### One bit per cell, in hatch direction

A camera sees hatching as two strong spatial frequencies at right angles.
They give the cell lattice and, cell by cell, which direction is there.
Tone changes only stroke width, so the bit survives any picture. And
because the bit is *which* carrier is present, not how dark a cell is, a
read compares two energies in the same cell: light falloff, toner density
and paper tint scale both alike and cancel. The hatch *phase* could carry
data too (strokes shifted by a fraction of their period), but a shift
$`\theta`$ keeps only $`\cos^2\theta`$ of the coherent carrier power that
finding the lattice depends on, −3 dB at a 45° shift, and on real reads it
carries no more data than data cells do.

### Cells of 16 px, lines 8 px apart

Settled on printed test sheets at 600 dpi, against lines 12 and 16 px apart
in 16 and 24 px cells. At 8 px spacing the thinnest unbroken diagonal line
is one pixel per row, 12.5% coverage, which sets the lightest tone; below
that lines break into dots with no visible direction. In a calibration
photo with random bits, cells read their direction correctly 98–100% of the
time from 20 to 70% coverage. Wider spacing read better at the extremes but
needs cells 1.5 times as large, so fewer cells per view; a 16 px cell with
lines 12–16 px apart holds only one or two line segments. 16 px cells hold
two periods along a row, about 2.8 across the lines.

The printer sets the line geometry; imaging sets the cell size. The
default printed cell is twice the device cell, 32 px at 600 dpi
(1.355 mm), because a laser prints
16 px cells (0.677 mm) cleanly, but the camera must resolve them at a
distance it can focus, through blur and an unsteady hand. At 16 px only a
good camera held steady reads them; at 32 px an ordinary phone camera held
by hand does fine.

### Interleave 2

Without interleave, $`h = h_x[i]\oplus h_y[j]`$ and every row repeats every
column's bit: a view 13 cells across sees 26 distinct bits, 13 times each.
Repetition averages noise but doesn't make wrong addresses look different.
With 2-bit symbols, even and odd rows read different bits, so the same view
sees 52, each 6 or 7 times, and wrong addresses differ from the right one in
more cells.

![Two places that look nearly the same without interleave and different with it](whitepaper/interleave.svg)

*Column bits at two real places on the chart, six rows of each. Their
symbols share all but one first bit (black), so without interleave they look
nearly the same however many rows you see. The second bits (blue) tell them
apart: orange marks the cells that differ.*

Interleave 4 would read each bit half as often, for more columns' worth of
information than a small view needs; 3 doesn't divide the blocks of 4.

### Strings of 127

The strings' length sets the chart's size, and few lengths will do. It must
be $`2^n-1`$, or it isn't a shift register string. And it must share no
factor with 7 or 9, the mask's sides in blocks. If it did, the strings and
the mask would start over together early, and the chart would repeat sooner
than it should:

| String | Factors | With this mask |
|---|---|---|
| 31 | 31 | 868 × 1116 cells |
| 63 | 7 × 9 | shares both sides |
| **127** | 127 | 3556 × 4572 cells |
| 255 | 3 × 5 × 17 | shares a 3 with 9 |
| 511 | 7 × 73 | shares the 7 |
| 1023 | 3 × 11 × 31 | shares a 3 with 9 |
| 2047 | 23 × 89 | 57,316 × 73,692 cells |

A chart of 31s would be 1.2 × 1.5 m, too small for a wall or a floor. One of
2047s would be 78 m across, and would leave the search 260 times as many
rivals. 127 sits alone in between.

**What size costs.** The best of $`N`$ chance matches scores about
$`\sqrt{2\ln N}`$, so a larger chart needs a stronger match before a fix can
be trusted: 6.0 for the 65 million candidates here. A plain chart has
strength to spare. The cost falls on small views of a chart with a payload,
such as puzzle pieces and close-ups, where only the address cells count until
the payload is read.

### The 28 × 36 mask

The mask's sides follow from its string in the same way: $`2^n-1`$ must
split into two factors that share nothing, and they should be close to each
other, so that a view sees as much of the mask one way as the other.

| String | Blocks | Mask | Phases to tell apart |
|---|---|---|---|
| 15 | 3 × 5 | 12 × 20 cells | 240 |
| **63** | 7 × 9 | 28 × 36 cells | 1008 |
| 255 | 15 × 17 | 60 × 68 cells | 4080 |

(31 and 127 are prime, and don't split.) A mask is best when a view holds
about one of it. The smallest repeats several times within a view, so its
later copies add nothing new. The largest has four times as many phases to
search, and no view the decoder reads would ever hold a whole one.

Besides hiding the stripes, the mask's phase is a check: only one
alignment in 1008 passes by chance, about 10 bits of protection. The mask
must also satisfy one rule: no shift of it may differ from itself by nearly a
rank-1 pattern, or the sequences could absorb the difference and the decoder
couldn't tell the phases apart. The share of the difference that a rank-1
pattern explains, $`\sigma_1^2/\lVert D\rVert_F^2`$, must stay under 0.5 for
every shift. This rule is what a mask with evenly spaced starting points
fails.

A different mask is a different symbology: charts made with one don't fix
under the other. Private experiments use their own mask for this reason, and
an incompatible future version should too, so older readers fail cleanly
instead of misreading.

### Address cells: a quarter, in 2 × 2 blocks every 4

Until a payload is read, its data cells look like noise, so the first fix
rests on the address cells alone. Two questions follow: how many, and where.

**Why not fewer?** A fix needs a strength of 6.25 to stand clear of the best of
65 million chance matches. Even if every read is perfect, $`n`$ address cells
can't score above $`\sqrt n`$. So a fix takes at least 40 address cells, and
more once there is noise:

| Address cells | In a 16-cell view | Highest possible strength |
|---|---|---|
| A quarter | 64 | 8 |
| An eighth | 32 | 5.7: never a fix |

An eighth would leave a sixth more room for the payload, so a short link
would need a view 14 cells across instead of 15. But no data cell can be used
before there is a fix, and the fix would then need a larger view than the
link. A quarter lets the address and a short link be read from views of about
the same size.

**Why this layout?** To find the mask's phase, the pair screen multiplies
cells a fixed distance apart, which works only if both are address cells or
both data cells. So the layout must repeat at that distance:

![Two layouts of address cells: blocks every 4 cells, and blocks along diagonals every 8](whitepaper/layouts.svg)

*Yellow: address cells, a quarter of all in both layouts. Blue: the nearest
pair the screen can use. Green: columns with at least one address cell. Rows
work the same way.*

Blocks along diagonals look better at first, since they read every column.
But their pairs are 8 cells apart, and a small view holds too few of them to
find the mask's phase: 64 in a view 16 cells across, against 192 for blocks
every 4, which have pairs 4, 8 and 12 apart. The price of blocks every 4 is
that half the columns go unread. The starting points are chosen with
that in mind: the 18 of 64 above counts only the columns and rows that are
read. The blocks are 2 × 2 so that they
cover an even and an odd row, and so read both interleaved bits of each
column they touch.

**Why one search is enough.** The app doesn't know in advance whether a chart
carries a payload, and searching for each kind separately would repeat the
costliest step, multiplying pairs of cells to find the mask's phase. This
pattern lets both kinds share those products, because it repeats every 4
cells along both rows and columns:

- **Pairs never mix.** Two cells 4 apart are always both address cells or
  both data cells, so a product is either wholly useful or wholly noise.
- **The unknown bit cancels.** 4 is a multiple of the interleave, so both
  cells of a pair use the same bit of the same column or row symbol.
- **The mask's phase places the pattern.** 4 divides 28 and 36, so each guess at the
  phase also says which cells are address cells, with nothing more to search
  for.

Other patterns fail on the first point. In the diagonal layout above, the
cell 4 away from an address cell is always a data cell, so pairs 4 apart say
nothing about a chart with a payload. It could share pairs 8 apart instead,
but those are the pairs a small view has too few of. A pattern with no short
repeat, such as address cells scattered at random, has no distance at which
the pairs match, so this step could not find the phase at all.

The repeat is what matters here, not the 2 × 2 shape: any four cells of a
4 × 4 tile would allow the same search.

The decoder forms the products once and adds them up twice: all of them, as
if every cell held the address, and the address cells' alone, as if there
were a payload. (For the second it adds pairs 8 and 12 apart, since it has
fewer to work with.) The better explanation wins, so the same search that
finds the address also tells whether the chart has a payload.

### Judgment calls: the 28-cell window, and strength 6.25

Two numbers are not derived. The window of up to 28 × 28 cells read around
the image center is as wide as the mask, and the search's cost grows with the
rows read; a handheld view usually decodes about 30 cells across. The least
it tries is 10 × 10.

Strength 6.25 trades fixes for safety. Reads recorded from a phone were
placed on this chart as 522,240 small views, most of them near the limit of
what can be read. At 6.25, 9 gave a wrong position. At 6, 34 did; at 6.5,
only 1, but about 2 more views in 100 with small payloads went unfound. The
confidence floor of 1.5 rejects close second places; strength does most of
the guarding.

### The payload code

Each data cell is one equation over the whole message, chosen by its
address. Any region gives equations and regions add up, so one view reads a
short message, and a long one comes together from several views or puzzle
pieces, in any order. Long messages decode by belief propagation, in time
linear in the cells: 1.05–1.17 data cells per message bit on clean reads,
1.2–1.45 on camera reads, close to the 1.15–1.3 the channel's capacity
allows. A better code could save only a few percent. Short messages are
solved exactly, by OSD, at about 5% more cells than a code built only for
them: the price of one code for every length.

### CRC-16

The decoder estimates how likely its answer is wrong, but the estimate is
too optimistic in the tail. Replaying puzzle-piece reads with the CRC off
gave 1 wrong link in 386 decodes when 2% of cells were confidently
misread, each wrong one claiming less than a one-in-a-million chance of
being wrong. The CRC is the real guard, and it also rejects evidence pooled
from two different charts. It costs 16 bits: a sixth of a short link, but
only about 1% of a 200-character text.

## 11. Code map

Every stage, and where to read it in
[`astrolabel-core/src`](../astrolabel-core/src).

| Stage | File | Function or item |
|---|---|---|
| Hatch geometry, tilt | chart.rs | `hatch_at`, `TILT_DEG`, `PERIOD`, `CELL` |
| FFT | fft.rs | `fft2_real` |
| Carrier peaks | chart.rs | `find_carriers` |
| Phase map and fit | chart.rs | `PhaseMap`, `accumulate`, `refit`, `FIT_SCHEDULE` |
| Grid offset, cell reads | chart.rs | `read_cells`, `OFFSETS` |
| Position code | codes.rs | `CodeSet`, `shift_register`, `SEQUENCE_X`, `SEQUENCE_Y`, `position_bit` |
| Mask | codes.rs | `MaskString`, `rank1_fraction` |
| Mask-phase screen | decode.rs | `pair_agreement` |
| Address search, kind of chart | chart.rs | `align_cells`, `scores`, `RESCORE` |
| Address cells | payload.rs | `is_address`, `SPLIT_PERIOD` |
| Tracking | chart.rs | `decode_chart_tracked` |
| Soft reads | payload.rs | `carrier_llrs`, `with_outliers` |
| Payload format | payload.rs | `Payload::new`, `parse`, `LINK_CODES` |
| Payload code | payload.rs | `SparseCode`, `DEGREES` |
| Payload decoders | payload.rs | `checks_hold`; `decode_span` and `osd`; `decode_long`, `Graph::propagate`, `span_score`, `Graph::peel_score` |

The figures are drawn by [`tools/whitepaper-figures.py`](../tools/whitepaper-figures.py),
those that show the position code from the chart's own strings. The
distances are counted by [`tools/pair-distances.py`](../tools/pair-distances.py).

## 12. Further reading

- Oppenheim and Schafer, *Discrete-Time Signal Processing*: the DFT,
  windowing (chapters 8–10).
- Hartley and Zisserman, *Multiple View Geometry in Computer Vision*,
  chapter 4: homographies and how to estimate them.
- MacKay, *Information Theory, Inference, and Learning Algorithms* (free
  online): LLRs, linear codes, belief propagation (chapters 16, 26, 47) and
  fountain codes (chapter 50).
- Luby, "LT codes", FOCS 2002; Shokrollahi, "Raptor codes", IEEE Trans.
  Inf. Theory 52(6), 2006.
- Fossorier and Lin, "Soft-decision decoding of linear block codes based on
  ordered statistics", IEEE Trans. Inf. Theory 41(5), 1995.
- RFC 7541, Appendix B: the HPACK Huffman table used for link characters.

Numbers given as measured come from camera recordings and replays; the rest
follow from the code.
