# impression

## compare

`impression compare <reference> <painting> [--profile <handling.json>] [--view-deg D] [--grid C] [--json <out.json>] [--diag <out.png>]`
scores a painting's colour, value and handling against its reference. It prints a JSON report and can save a diagnostic image.

`--profile <handling.json>` reads the viewing angle from the handling profile's `view_deg`. An explicit `--view-deg`
overrides the profile in either flag order. With neither flag, the viewing angle is 30 degrees.

## sample

```text
impression sample <image> <area> [<area> ...] [--against <other>] [--clusters K] [--grid CxR] [--json <out.json>]
```

Give a box as `x0,y0,x1,y1` or a polygon as `'poly:x,y;x,y;x,y;...'`. Quote polygons in the shell and supply at
least three vertices. Coordinates are in the first image's pixels and may be fractional. A box includes pixel
centres on its left and top edges and excludes those on its right and bottom edges. Polygons use the even-odd rule.
Each area is clipped to the canvas and must contain at least one pixel centre.

The mean is the colour the passage mixes to. It averages all selected pixels in linear-light RGB, then reports D65
Lab and sRGB hex. `l_spread` is the population standard deviation of the individual L* values, and `chroma` is the
chroma of the mean. `--grid CxR` divides the clipped area's bounding box into 1–32 columns and 1–32 rows. Each cell
gives the same linear-light mean, in Lab. Rows run from top to bottom and empty cells are `null`.

An area that averages to grey may contain three clean colours side by side. `--clusters K` reports up to eight Lab
k-means centres with their hex colours and pixel shares, largest first. The default is three clusters and zero
switches them off. The first centre is the pixel nearest the area's median L*. Each later seed is the sampled pixel
farthest in squared Lab distance from its nearest centre. Empty centres use the same rule. Ties go to the first
pixel in row order. Lloyd iterations stop when assignments settle or after 50 iterations. Clustering uses a fixed
stride through the area pixels in row order. `cluster_stride` gives the step, chosen to keep the sample at 40,000
pixels or fewer. Shares describe that sample and are rounded to hundredths that sum to one.

`--against` uses the same centre crop and area resizer as `compare`. It crops the other image to the first image's
aspect ratio, refusing trims over 6% per edge. `compare` scores at a working size capped at 768 pixels on the long
edge. `sample` resizes the crop to the first image's full dimensions, so both images use the same pixel centres.
`delta_e` is CIEDE2000 between their means.

The JSON `areas` array follows the order on the command line. It goes to stdout and, with `--json`, to the named
file. A one-line summary for each area goes to stderr.
