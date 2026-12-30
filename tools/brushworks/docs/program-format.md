# Brushwork program format

A program describes a canvas and an ordered series of passes. The CPU renderer expands each pass into whole brushstrokes, lays their pieces in order and lights the paint. Coordinates and lengths are in canvas pixels. The origin is the top left, x increases to the right and y increases down. Angles are in degrees, measured from positive x.

For a first program you need the document and canvas, colours, brushes and regions, the explicit stroke, and the fill
and scatter tables; the formulas under them and [Figures](#figures) (heads) can wait. A worked example is in
[quick-start.md](quick-start.md).

## Document and canvas

| Field | Type and meaning | Default or limit |
| --- | --- | --- |
| `format` | String identifying the format | Required, exactly `brushworks-program/1` |
| `title` | String | Optional |
| `notes` | Array of free-text strings retained with the document | Empty. Rendering never reads the notes |
| `canvas` | Object described below | Required |
| `palette` | Object mapping names to colours | Empty |
| `brushes` | Object mapping names to brush settings | Empty |
| `regions` | Object mapping names to polygons | Empty |
| `figures` | Object mapping names to construction figures | Empty |
| `timeline` | Duration, frame rate and animation tracks | Optional |
| `passes` | Array of passes in drawing order | Required. An empty array produces the lit ground |

| Canvas field | Type and meaning | Default or limit |
| --- | --- | --- |
| `width`, `height` | Integer side lengths in pixels | Required, each 16 through 2048 |
| `ground` | Colour covering the bare canvas | Required |
| `weave` | Number controlling the height of the irregular canvas grain in the light (no regular threads) | 0.02 |
| `varnish` | Number multiplying the lit paint's chroma | 1.2 |
| `body` | Number controlling paint thickness and relief lighting | 0.4 |

Numbers must be finite. The reader rejects unknown fields and repeated names in the palette, brushes, regions and figures maps. A pass has a required string `name`, an optional boolean `dry` (default false) and a required array `items`. Each item is an object with one key, `stroke`, `fill`, `scatter` or `stream`. Inside any of these four objects, optional `id` is a nonempty string unique among all items in all passes. Optional `on` names a figure solid as `"<figure>.<solid>"`, including a solid added with `attach`. Both fields are checked in static programs. They affect the painting only when evaluating a timeline. A program may expand to at most 200,000 brushstrokes across all passes.

## Colours

A colour is a six-digit sRGB hex string such as `"#2d5fa8"`, a palette name such as `"blue"`, or an object such as `{"mix":[["blue",1],["#edd275",2]]}`. A mix contains at least one `[colour, parts]` pair. Each part count is a positive number. Components may themselves be mixtures or names. Names may refer forward. A branch may contain up to eight colour definitions. Each palette entry or inline mixture counts as one level, including a named mixture as one level. An unresolved name, cycle or excessive depth reports the offending entry.

Mixing uses Kubelka–Munk absorption over scattering. Each component contributes its K/S spectrum in proportion to its parts. The summed spectrum is converted to sRGB. A one-component mixture keeps that component's colour. Every resolved colour, including intermediate mixtures and the ground, is rounded to the nearest 8-bit sRGB value before use.

## Brushes and regions

All fields in a named brush are optional. A stroke or generator may name one with the string `brush`. An inline setting overrides the named setting, and the resulting brush must specify a tool. An item can also give the tool directly.

| Brush field | Type and meaning | Default and range |
| --- | --- | --- |
| `tool` | One of `flat`, `filbert`, `round`, `knife` | Required on the resolved brush |
| `load` | Amount of paint carried: its thickness. With `ridges` 1 the brush's relief scales with its width, × clamp(width / 40, 0.3, 1.5); level paint (`ridges` 0) stands 0.56 × load whatever the width | 1, from 0 to 4 |
| `opacity` | Opacity of the deposited paint | 1, from 0 to 1 |
| `pickup` | Strength of the carried pigment in the stroke | 0, from 0 to 2 |
| `wet` | Fraction of open paint worked into the brush's paint. Paint stays open until the next pass with `dry`: everything laid earlier in the same pass, and in earlier passes since the last `dry`, is open | 0, from 0 to 1 |
| `tooth` | Height at which a dry brush skims the relief | 0, from 0 to 2 |
| `alt_share` | Fraction of bristles carrying the alternate colour | 0.22 (`ALT_SHARE`), from 0 to 1 |
| `bend` | Curvature within each piece | 0, from −2 to 2. Scatter can sample a range |
| `end` | Knife only: cut both ends straight at this many degrees from square across the stroke, parallel to each other and as soft as the sides | The knife's own rounded, slanted ends. From −60 to 60; 0 is square. Any other tool refuses it |
| `softness` | Width in pixels over which each side of the stroke fades in, inside its width | The tool's own margin (flat 1.2 + 0.03 × width, filbert 2.2 + 0.03 × width, round 0.55 + 0.14 × width up to 1.4, knife 0.8). Greater than 0, at most 600 |
| `ridges` | How much of the brush's own relief the paint keeps: bristle ridges, side lips and the paint thinning toward the lift (1), or the same paint laid level as a smooth raised body (0) | 1, from 0 to 1 |

A region has required `points`, an array of 3 through 4096 `[x,y]` number pairs, optional `feather`, a nonnegative distance in pixels (default 0), and optional `smooth`, a boolean (default false). The last vertex connects to the first. A region reference accepts its name or the inline object.

With `smooth` true the region's outline is the closed centripetal Catmull-Rom spline through its points instead of their polygon. Repeated consecutive points are dropped (the last point too when it repeats the first). Each segment from `p1` to `p2`, with neighbours `p0` and `p3`, is the cubic Hermite curve with end tangents `m1 = d1 × ((p1 − p0) / d0 − (p2 − p0) / (d0 + d1) + (p2 − p1) / d1)` and `m2 = d1 × ((p2 − p1) / d1 − (p3 − p1) / (d1 + d2) + (p3 − p2) / d2)`, where each `d` is the square root of the distance between its two points, evaluated in double precision at `n` even parameter steps from `p1` (exclusive of `p2`), `n = max(1, ceil(3 × L))` with `L` the longest of `|m1| / 3`, `|m2| / 3` and `|p2 − p1 − (m1 + m2) / 3|`, so no piece is longer than 1 px. That polygon then stands for the region everywhere: coverage, feather, masks, outline fields and the 4,000,000-cell limit. The written program keeps the original points and `smooth`. With fewer than three distinct points the outline is the points themselves.

Coverage uses the even–odd crossing rule. A hole traced inside the outer ring (through a slit) is cut out, but any part of it that lies outside the outer ring is filled: crop holes to the outer ring. With zero feather it is 1 inside and 0 outside. With positive feather, let `d` be the distance to the nearest polygon segment, positive inside and negative outside. Set `t = clamp(0.5 + d / (2 × feather), 0, 1)`. Coverage is `t × t × (3 − 2 × t)`, reaching 0 and 1 one feather distance from the edge. Clip masks sample this at pixel centres in the feathered bounds intersected with the canvas. Pieces using the same region share its mask.

## Figures

A figure constructs named regions and a face value plan. It lays no strokes. Name each figure with a nonempty string containing no dot. One head unit is the height from crown to chin. In each joint frame, x runs to the subject's left, y up and z forward out of the face.

| Figure field | Type and meaning | Default or limit |
| --- | --- | --- |
| `canon` | Built-in name `"loomis-head"`, `"loomis-bust"` or inline canon object | Required |
| `attach` | Array of additional canon solids | Empty |
| `stretch` | Multipliers `[sx,sy,sz]` in each joint's local axes | `[1,1,1]`, each positive |
| `place` | Root origin `at:[x,y]` in canvas px and positive `scale` in px per head unit | Exactly one of `place` and `fit` |
| `pose` | Object mapping joint names to `[yaw,pitch,roll]` in degrees | Zero angles for omitted joints |
| `fit` | Object mapping canon landmarks to canvas `[x,y]` or `[x,y,weight]` | At least three. Positive weight defaults to the canon weight. Only non-root joints may also have a pose |
| `feather` | Region feather in canvas px | 2, nonnegative |
| `light` | Direction, optional colour key and value adjustments below | Optional |

### Canon

A canon has a string `name`, a nonempty `joints` array, a `solids` array and a `landmarks` object. Optional `notes` are an array of strings. Each joint has a unique `name` and an optional `at:[x,y,z]`, default zero. The first joint is the root and has no parent. Every other joint's `parent` names an earlier joint and its `at` gives its origin in that parent's frame.

Each solid has a unique `name`, a `joint` and exactly one kind. All positions, radii and sizes below are in local head units.

| Kind | Fields |
| --- | --- |
| `sphere` | `centre:[x,y,z]` and positive `radius` |
| `ellipsoid` | `centre` and positive `radii:[a,b,c]` along x, y and z |
| `capsule` | Endpoints `from`, `to` and positive `radius` |
| `box` | `centre` and positive full `size:[w,h,d]` along x, y and z |
| `planes` | An `inside` point, `vertices` mapping names to points and `faces` mapping names to ordered loops of at least three distinct existing vertices |

Each landmark maps a name to `{joint,at,weight?}`. Its positive fit weight defaults to 1. Optional `occlusion` maps face names to numbers from 0 to 1, default 0. Optional `guides` is an array. A sphere or ellipsoid guide has `{name,on,normal,offset}`, where `on` names the solid. The plane is `n·p = offset` with unit normal n and p relative to the centre. For radii r it must cut the surface, `|offset| < |r × n|` where the multiplication is componentwise. A planes guide has `{name,on,through}` with at least two vertex names in traversal order.

Each vertex, face, landmark, occlusion entry or guide with suffix `-l` also supplies its `-r` counterpart. Reflect x for vertex and landmark positions and for section normals. Replace `-l` vertex references in mirrored faces and through guides with `-r`. Reverse the mirrored face loop. Mirrored occlusion has the same value. An authored name colliding with a copy is an error. Solids and joints retain their authored names.

### Bust and attachments

`loomis-bust` uses the Loomis head's solids, landmarks, guides and occlusion. Its root joint `chest` is at the pit of the neck. Joint `neck` is at `[0,0.04,−0.14]` in the chest frame and `head` is at `[0,0.92,0.16]` in the neck frame. After the head's `ball` and `head` solids come the `ribcage` ellipsoid and `shoulders` capsule on the chest, then the `neck` capsule on the neck. The bust adds the landmarks `pit`, `shoulder-l` and its mirror `shoulder-r`.

A figure's `attach` array appends solids in order before canon validation and mirroring. Each uses the solid schema above, names an existing joint and needs a name unique across the combined solids. An attached planes solid mirrors its left vertices and faces and keeps its authored solid name. Its outline and faces supply the usual figure regions. For example, `"attach": [{"name":"cap","joint":"head","ellipsoid":{"centre":[0,0.08,-0.06],"radii":[0.5,0.5,0.52]}}]` puts a cap on the head joint. A fill on figure `maid` can use `maid.cap` for both its region and its carrying solid.

### Pose and fit

Stretch every position componentwise before posing, including joint offsets, endpoints, inside points and landmarks. Stretch box sizes and ellipsoid radii along their axes. A stretched sphere has radii `radius × [sx,sy,sz]`. Multiply capsule radius by `cbrt(sx × sy × sz)`. Construct guide sections on the original surface, then stretch their points.

With standard right-handed rotations on column vectors, `R = Ry(yaw) Rx(−pitch) Rz(−roll)`. Positive yaw turns the face toward canvas right, positive pitch lifts the chin and positive roll tips the crown clockwise. The root has world rotation R and origin zero. For a child, `W = Wparent R` and `origin = origin_parent + Wparent at` using the stretched offset. Its stretched point p is at `origin + W p = [X,Y,Z]`. Orthographic projection gives `[tx + scale × X, ty − scale × Y]` with `[tx,ty] = place.at`. Larger Z is nearer.

Fit holds the supplied child angles fixed and solves for root yaw, pitch, roll, tx, ty and ln(scale). Each observation contributes two residuals `sqrt(weight) × (projected − placed)`. Try yaw −60, −30, 0, 30, 60 in order, each at pitch −30, 0, 30 and roll 0. Start translation at the weighted canvas centroid. Start scale at the weighted RMS distance of the targets from their centroid divided by the corresponding distance for the stretched landmarks projected at zero pose and unit scale.

Use Levenberg–Marquardt for up to 200 iterations per start. Forward differences use `h = 1e−6 × max(1, |qⱼ|)`. For `A = JᵀJ`, add `λ × (Aⱼⱼ + 1e−9)` to each diagonal, starting at λ = 0.001. Accept a decrease in squared residuals and divide λ by 3, down to 1e−9. Otherwise multiply λ by 4 and retry until λ exceeds 1e9. Stop when every step component has magnitude below 1e−10. Take the lowest final sum of squares, keeping the earlier start on a tie. Report `rms = sqrt(sum of squares / sum of weights)` and each fitted point's unweighted `fitted − placed` vector in px.

### Projected regions and guides

Each solid S of figure F supplies region `F.S`. For an ellipsoid with `M = W diag(radii)`, use the first two rows M₂. The two eigenvectors of `M₂ M₂ᵀ` give the projected ellipse axes, and the square roots of its eigenvalues give their lengths before canvas scaling. Sample 72 evenly spaced parameter angles. A capsule outline is the convex hull of two 72-point circles at its projected ends. Their radius in px is the stretched radius times scale. For a box take the hull of its eight projected corners, and for planes take the hull of all projected vertices. Hulls use Andrew's monotone chain.

Each planes face gives `F.S.face`. A box has `front` (+z), `back` (−z), `left` (+x), `right` (−x), `top` (+y) and `bottom` (−y). Normalize the Newell normal of the stretched face loop, flip it when its dot product with `centroid − inside` is negative, then rotate it into camera space. A face with normal z > 0 is visible. Its region uses the projected face loop and the figure feather. A hidden face keeps its region name with three identical points at its projected centroid and zero feather, giving zero coverage. Regions work in stroke clips, generators and lint focus. A generated region name clashing with an existing one is an error.

Sample each section guide at 240 even angles on its unit-sphere circle. Consecutive samples whose stretched ellipsoid surface normals have positive camera z form one visible polyline, including across the sampling seam. A through segment is visible when its stretched midpoint minus the stretched inside point has positive z after rotation.

### Light and value plan

`light.from:[x,y,z]` gives the nonzero direction toward the light in camera space, with x right, y up and z toward the viewer. Normalize it to L. With no light object use the viewing direction `[0,0,1]`. For every face, including hidden ones, `k = normal·L` gives class `shadow` for k ≤ 0, `half-tone` for 0 < k < 0.5 and `light` for k ≥ 0.5. Optional `light.occlusion` entries in [0,1] override canon entries per face, with the same mirroring.

Optional `light.key` is an array of at least two colours in any palette form. Resolve to 8-bit sRGB and take the lowest and highest CIE L*, lo and hi. Set `Y(l) = ((l+16)/116)³` above 8, otherwise `l/903.3`. Its inverse is `L(y) = 116 cbrt(y) − 16` above 0.008856, otherwise `903.3 y`. The planned value starts at `L(Y(lo) + (Y(hi) − Y(lo)) × max(k,0) × (1 − occlusion))`.

With `core:{width,depth}`, subtract `depth × max(0, 1 − |k|/width)`. Width is in (0,1] and depth is nonnegative L*. With nonnegative `reflect` and k < 0, add `reflect × min(−k,1)` L*. Clamp to [lo,hi]. With integer `steps` N ≥ 2, divide this interval into N equal-width bands and use the centre of the containing band. The upper endpoint belongs to the top band.

Stable-sort the key by L*. At the range endpoints use the single nearest key colour. Otherwise bracket the planned L* with adjacent entries a and b. Bisect t in [0,1] for 40 iterations against the L* of the palette's 8-bit-rounded Kubelka–Munk mix, then round t to three decimal places. Suggest `{"mix":[[a,1−t],[b,t]]}`, retaining the key entries as written. At t = 0 or 1 use the single colour.

Palette names `F.S.face` are added only when `light.key` is given. Nothing else changes what a palette name means. A generated name clashing with an existing palette entry is an error. In Rust, `figures(&program)` returns a report per figure with the solved placement and pose, fit measurements, face plan in ascending depth order (ties by region name), solid outlines, visible guide segments and all projected landmarks.

## Explicit stroke

| Field | Type and meaning | Default or limit |
| --- | --- | --- |
| `seed` | Unsigned 32-bit integer identifying the sweep's bristles | Required, 0 through 4294967295 |
| `path` | Array of `[x,y]` number pairs in drawing order | Required, 2 through 4096 points |
| `width` | Even width in pixels | Supply exactly one of `width`, `widths`, `nib` |
| `widths` | Array with one width per path point | Each piece uses the mean of its endpoint widths |
| `nib` | Object with required numeric `width`, `angle` and `edge` | Angle in degrees. Edge is the minimum fraction of the width, from 0 to 1 |
| `color` | Main colour | Required |
| `alt` | Colour on the alternate bristles | Main colour |
| `carry` | Pigment carried at the end of the sweep | Optional. The picked pigment starts at `color` and interpolates linearly to `carry` along the path. Without `carry`, it stays at `color` |
| `clip` | Region name or inline polygon | Optional |
| `brush`, brush settings | Named brush and inline overrides | As above |

Every supplied width must be greater than 0 and at most 1200 px, including point widths, nib widths and generated widths. A nib makes a mark of `width × max(edge, |sin(direction − angle)|)`. Each whole stroke becomes one sweep with its seed as the engine identity. The engine emits a piece for each segment at least 0.05 px long. Stroke counts include the whole sweep even if it produces zero pieces.

## Generators

Both generators require an unsigned 32-bit `seed` and a named or inline `region` and take the same brush settings as a stroke. Supply exactly one of `color`, `colors` and `colors_by`. A `color` applies to every touch. A `colors` list is a nonempty array of `[colour, weight]` pairs with positive finite weights. Each kept cell picks one colour in proportion to those weights. The optional `alt` colour applies to the `alt_share` fraction of each stroke's bristles and defaults to that stroke's main colour.

`colors_by` varies the pick across the region. It takes a positive finite `reach` in pixels and a nonempty array of `places`. Each place has a finite canvas position `at: [x,y]` and its own `colors` list. Choose a reach about equal to the spacing between places so neighbouring places blend.

At the jittered stroke centre, let `dᵢ²` be the squared distance to place i. Compute `sᵢ = exp(−(dᵢ² − min d²) / reach²)` so the nearest place has weight 1 even far from all the places. The probability of an entry is `(sᵢ / Σs) × (entry weight / sum of weights at place i)`. Concatenate the lists in document order, keeping repeated colours in their original positions. Multiply `unit(7)` by the actual total weight and pick the first entry whose cumulative weight exceeds that value. With one place this gives exactly the same strokes as its `colors` list.

A numeric `angle`, a nonempty `flow` array of `[x,y,angle]` anchors, and a `field` object are mutually exclusive direction sources. The default angle is 0. For flow, double the anchor angles, average their unit vectors with weights equal to inverse squared distance, then halve the angle of the sum. At an anchor position only the coincident anchors contribute. Doubling makes a stroke axis at 179 degrees close to one at 1 degree.

A `field` supplies an axis at every point. For `{"around":[cx,cy],"squash":k}` and `{"radial":[cx,cy],"squash":k}`, let `dx = x − cx` and `dy = y − cy`. The first field follows tangents to the ellipses `dx² + (dy/k)² = R²` at angle `atan2(k × dx, −dy/k)`. The second follows their normals at `atan2(dy/k², dx)`. Both give angle 0 at the centre. The optional `squash` is finite and positive, with default 1. For `{"outline":"along"}`, let θ be each polygon edge's angle and d the distance from the point to that finite segment. Sum `(cos(2θ), sin(2θ)) / (d² + 1)` over all nonzero-length edges, including the closing edge. The axis is half the angle of the sum. `{"outline":"across"}` adds 90°.

Both generators take a nonnegative `angle_jitter` in degrees (default 0). Add `signed(3) × angle_jitter` to the axis, using the same sample throughout a stroke. With `follow` set to true (default false), trace from the cell centre in both directions. Use the sampled length and width to set `n = clamp(ceil((length/2) / width), 1, 4)` and step size `h = (length/2) / n`. The initial heading is the jittered centre axis for the forward trace and its negation for the backward trace. At each step, align the jittered unit axis at the current point with the previous step's heading by reversing it if their dot product is negative. Take a half-step along that axis to find the midpoint. Align the jittered axis there with the same previous heading, then advance the full `h` from the original point along the midpoint heading. Use this advance as the heading for the next step. After n steps each way, reverse the backward points and append the centre and forward points, giving `2n + 1` points in drawing order.

### Fill

| Field | Type and meaning | Default or limit |
| --- | --- | --- |
| `width` | Nominal sweep width in pixels | Required, greater than 0 through 1200 |
| `width_jitter` | Maximum fractional width variation per sweep | 0, from 0 to 0.9 |
| `spacing` | Row pitch in pixels | 0.75 × width, positive |
| `length` | Cell length and nominal sweep length in pixels | 4 × width, positive |
| `length_jitter` | Maximum fractional length variation | 0.25, from 0 to 1 |
| `wobble` | Maximum perpendicular displacement at the middle of the sweep, in pixels | 0, nonnegative |
| `edge` | Centre retention across the outline, `"kept"` or `"lost"` | `"kept"` |
| `clip` | Boolean applying the generating region to the whole sweep | True with `"kept"`, false with `"lost"` |

Rotate canvas coordinates by the negative base angle. For flow, the base angle is half the angle of the unweighted sum of the doubled-angle anchor vectors. Every `field` has base angle 0. Cover the projected region bounds with cells `length` wide and `spacing` high. Odd rows shift half a cell in the positive along direction. Jitter each cell centre by up to 0.25 cell along and 0.15 cell across. A kept edge accepts centres with coverage at least 0.5. A lost edge extends the bounds by `feather` on all sides before projection and accepts a centre when `unit(31) < coverage(centre)`. Strokes thin out through the feather band and can straddle the outline. An explicit `clip` overrides either edge's default.

Each sweep has width `width × (1 + signed(30) × width_jitter)`, subject to the 1200 px width limit above. Default spacing and length use the nominal width. With `follow` false, the two endpoints sit half a sampled length either side of the centre along the jittered direction. Displace the middle point by `w = signed(5) × wobble` along the left normal. With `follow` true, trace the path first. At each interior point i, displace it by `w × sin(π × i / (2n))` along the local left normal `(−uy, ux)`, where `(ux, uy)` is its jittered unit axis oriented in drawing order. The endpoints stay on the trace.

### Scatter

| Field | Type and meaning | Default or limit |
| --- | --- | --- |
| `spacing` | Side length of an axis-aligned square cell in pixels | Required, positive |
| `size` | Two widths `[min,max]` in pixels | Required, ordered, both greater than 0 through 1200 |
| `size_bias` | Exponent for the width sample. Values above 1 favour small touches and values below 1 favour large touches | 1 (uniform), greater than 0 through 10 |
| `aspect` | Two length/width ratios `[min,max]` | `[1,2]`, positive and ordered |
| `bend` | Two bend settings `[min,max]` | Named brush bend at both ends, otherwise `[0,0]`. Ordered within −2 to 2 |
| `density` | Base probability of keeping a touch at full coverage | 1, from 0 to 1 |
| `clump` | Object with a feature `size` in pixels, an `amount` controlling how strongly touches gather, and optional `coverage`, the share of the canvas inside clumps | Optional. Requires `size > 0` and `amount` from 0 to 1. `coverage` ranges from 0.05 to 0.95 and defaults to about half the canvas |
| `clip` | Boolean applying the generating region to each touch | False |

Scatter examines the cells touching the region's feathered bounds. Jitter each centre by up to half a cell on each axis. Keep a cell when its density sample is less than `density × coverage(centre) × m`, where `coverage(centre)` is the region's feather coverage and `m` is 1 without clumping. For the uniform sample `u` from channel 4, the width is `min + (max − min) × u^size_bias`. At bias 1, use `u` directly. Aspect and bend are uniform in their ranges. Length equals width times aspect. With `follow` false, two endpoints sit half a length from the centre along the sampled direction. With `follow` true, trace using that width and length.

For clumping, evaluate two octaves at the jittered canvas centre `[x,y]` in double precision. In an octave with scale `s` and channel `k`, set `gx = x / s`, `gy = y / s`, `X = floor(gx)` and `Y = floor(gy)`. Each integer lattice corner `(i,j)` has value `(h(seed XOR 0x6C756D70,i,j,k) >> 8) / 16777216`. Bilinearly interpolate the four corners from `(X,Y)` to `(X+1,Y+1)`, first across x and then along y, with weights `smooth(gx − X)` and `smooth(gy − Y)`, where `smooth(t) = t × t × (3 − 2 × t)`. Combine the samples as `c = (octave(size,21) + 0.35 × octave(size / 2.1,22)) / 1.35`. The same seed and clump settings give the same clumps wherever regions overlap.

`clump.coverage` sets the share of the canvas inside clumps, where `c` exceeds the window centre. It ranges from 0.05 to 0.95 and defaults to about 0.5. With low coverage the clumps are sparse, while touches in their interiors stay as dense as `density` specifies. `density` is capped at 1, so for more touches inside a clump lower `spacing` instead. At the default coverage, average density falls by a fraction of about `amount / 2`.

When `coverage` is absent or exactly 0.5, use the literal window endpoints `lo = 0.42` and `hi = 0.58`. For any other coverage `p`, read `p` as a 32-bit float and use double precision to set `lo = q(1 − p) − 0.08` and `hi = q(1 − p) + 0.08`. In both cases, set `t = clamp((c − lo) / (hi − lo), 0, 1)` and `m = 1 − amount + amount × smooth(t)`. Linearly interpolate between adjacent entries of the measured quantile table for `q`.

| Quantile level | q | Quantile level | q |
| ---: | ---: | ---: | ---: |
| 0.05 | 0.224386 | 0.55 | 0.523672 |
| 0.10 | 0.275352 | 0.60 | 0.547732 |
| 0.15 | 0.313552 | 0.65 | 0.572324 |
| 0.20 | 0.345924 | 0.70 | 0.597853 |
| 0.25 | 0.375055 | 0.75 | 0.624808 |
| 0.30 | 0.402042 | 0.80 | 0.653873 |
| 0.35 | 0.427554 | 0.85 | 0.686346 |
| 0.40 | 0.452097 | 0.90 | 0.724490 |
| 0.45 | 0.476110 | 0.95 | 0.775477 |
| 0.50 | 0.500000 | | |

### Cell identity and order

Integer cell indices `i` (along) and `j` (across) are relative to the canvas origin, including for polygons extending above or left of it. A generator may examine up to 4,000,000 cells. The same seed and indices reproduce every hash sample in a cell that survives a region edit. Outline directions and clip masks follow the edited polygon.

The hash `h(seed,i,j,k)` uses the engine's 32-bit mixing steps. All arithmetic wraps modulo 2³². The indices contribute their low 32 bits.

```text
mix(x):
    x = (x XOR (x >> 16)) × 0x7FEB352D
    x = (x XOR (x >> 15)) × 0x846CA68B
    return x XOR (x >> 16)

a = mix(seed XOR (i × 0x9E3779B1))
b = mix(a XOR (j × 0x85EBCA6B))
h = mix(b XOR (k × 0xC2B2AE35))
```

Channel 0 gives the stroke seed. For a random sample use `unit(k) = (h >> 8) / 16777216`, in [0,1), and `signed(k) = 2 × unit(k) − 1`. Channels 1 and 2 move the centre. Channel 3 varies direction. Fill uses 4 for length, 5 for wobble, 30 for width jitter and 31 for lost-edge retention. Scatter uses 4 for width, 5 for aspect, 6 for bend and 8 for retention. Its clump octaves use channels 21 and 22, indexed by lattice corner with `seed XOR 0x6C756D70`. Channel 7 picks from the supplied colour list or the `colors_by` list blended at the jittered centre. Each generator sorts its accepted strokes by the unsigned hash on channel 99, then by signed `(i,j)` for ties. The order between items and between passes stays as written. A stroke's bristles come from its own seed, never its position in the list.

## Stream

A stream lays short sweeps along one polyline. Each touch keeps its own seed as its centre advances along the path.

| Field | Type and meaning | Default or limit |
| --- | --- | --- |
| `seed` | Unsigned 32-bit stream seed | Required |
| `path` | Canvas polyline of finite `[x,y]` points | Required, 2 through 4096 points |
| `count` | Number of touches | Required integer, 1 through 512 |
| `length` | Touch length in px | Required, greater than 0 and at most 1200 |
| `width` | Even touch width in px | Required, greater than 0 and at most 1200 |
| `color`, `alt` | Main and alternate bristle colours | Main required, alternate defaults to main |
| `phase` | Offset in whole path lengths | 0, any finite number |
| `fade` | Distance in px over which a touch fades at either end | `length`, nonnegative. Zero gives full brush opacity |
| `clip` | Region name or inline polygon | Optional |
| `brush`, brush settings | Named brush and inline overrides | As for a stroke |
| `id`, `on` | Item name and figure solid | Optional |

Let L be the total polyline arc length. For k from 0 through count − 1 in that order, set u to the fractional part of `k/count + phase` (subtract its floor). The centre distance is c = uL. Use the interval from `max(0, c − length/2)` through `min(L, c + length/2)`. Take `max(2, ceil(length/2) + 1)` equally spaced arc distances including both ends and interpolate each on its polyline segment. A zero-length interval gives coincident points. Each touch still counts as one sweep toward the program's stroke limit.

The stroke seed is `h(seed,k,0,0)` from Cell identity and order. For positive fade set x = clamp(min(c,L − c)/fade, 0, 1) and multiply the resolved brush opacity by x²(3 − 2x).

## Animation

The optional `timeline` object has positive `duration` in seconds, integer `fps` from 1 through 120, boolean `loop` (default false) and an array `tracks`. The frame count n = round(duration × fps) must be at least 1, fit in the target's unsigned index type and differ from duration × fps by at most 1e−6. Frames are numbered 0 through n − 1. Frame k is at k / fps seconds.

Each track has a string `target`, a nonempty `keys` array of `[time,value]` pairs and optional `ease` set to `"linear"` (default) or `"smooth"`. A target may occur once. Key times are finite seconds in [0,duration], strictly increasing. Values must have the target's shape.

| Target | Key value | Requirement |
| --- | --- | --- |
| `figures.<f>.pose.<joint>` | `[yaw,pitch,roll]` in degrees | Existing joint. Fit supplies the root of a fitted figure |
| `figures.<f>.place.at` | Canvas `[x,y]` | Figure uses `place` |
| `items.<id>.opacity` | Number in [0,1] | Existing item |
| `items.<id>.phase` | Number | Existing stream |

Evaluate each component separately. At a key use its value. Before the first key hold the first value, and after the last hold the last value. For consecutive keys i and i+1 set h = tᵢ₊₁ − tᵢ and s = (t − tᵢ)/h. Linear easing gives (1 − s)vᵢ + s vᵢ₊₁. Smooth easing gives the cubic Hermite value

```text
(2s³ − 3s² + 1)vᵢ + (s³ − 2s² + s)h mᵢ + (−2s³ + 3s²)vᵢ₊₁ + (s³ − s²)h mᵢ₊₁
```

An interior tangent is mᵢ = (vᵢ₊₁ − vᵢ₋₁)/(tᵢ₊₁ − tᵢ₋₁). Both end tangents are zero except when `loop` is true, there are at least three keys, the first and last times are 0 and duration, and their values agree. Then, with j the last key index, both end tangents are (v₁ − vⱼ₋₁)/(t₁ + duration − tⱼ₋₁). This joins the smooth curve across the wrap with a common first derivative. Evaluation outside the keyed interval still holds its endpoint.

Untracked values come from the authored program. The figure's own pose and placement, including the solution of a fit, are its rest pose. Expand the painting there once. Region coverage, cell selection, stroke order, seeds, palette colours and figure reports all come from this rest construction. At time t a tracked opacity, clamped to [0,1] after interpolation, replaces the resolved brush opacity on every stroke of its item. A tracked stream phase replaces the authored phase at its full value. Sample the stream's touches and apply their end fade before carrying them. Each figure takes its rest pose with tracked joints and placement replaced at t, using the same stretch and scale.

Only a stroke with `on` follows a solid. Let (Oᵣ,Wᵣ) and (Oₜ,Wₜ) be that solid's joint origin and world rotation at rest and at t, as in Pose and fit. When both joint frames and both placement origins are bitwise equal, keep the stroke, its clip and its opacity exactly as expanded. Otherwise, for each rest path point p, set X = (p.x − atᵣ.x)/scale and Y = (atᵣ.y − p.y)/scale. Find its front depth Z on the stretched rest solid by the rules below. Carry the point in joint coordinates.

```text
local = Wᵣᵀ ([X,Y,Z] − Oᵣ)
Pₜ = Oₜ + Wₜ local
p′ = [atₜ.x + scale × Pₜ.x, atₜ.y − scale × Pₜ.y]
```

Use double precision and store the final coordinates as 32-bit floats, saturating at ±f32::MAX if a carried coordinate exceeds the finite storage range. Carry every vertex of a named or inline clip the same way. The resulting inline polygon keeps its feather and smooth flag. Stroke width, colours, seed and all other brush settings keep their expanded values.

- **Sphere or ellipsoid.** Let c and r be the stretched local centre and radii, with r = radius × stretch for a sphere. Set D = diag(1/r), a = D(Wᵣᵀ([X,Y,0] − Oᵣ) − c), b = D Wᵣᵀ[0,0,1], z₀ = −(a·b)/(b·b), u = a + z₀b and q = u·u. For q < 1 the depth is Z = z₀ + sqrt((1 − q)/(b·b)). Else use Z = z₀, the ray's closest approach in unit-sphere coordinates. The world normal is normalize(Wᵣ D(a + Zb)).
- **Capsule.** Stretch the endpoints and transform them into rest world coordinates A and B. Use the same stretched radius ρ as for projection. Find the closest point of the projected xy segment to (X,Y), clamping its parameter s to [0,1] and using s = 0 for a projected point. Set C = A + s(B − A) and d² = (X − C.x)² + (Y − C.y)². Inside the radius use Z = C.z + sqrt(ρ² − d²), elsewhere Z = C.z. The normal is normalize([X,Y,Z] − C), or [0,0,1] for a zero vector.
- **Box or planes.** For each face with outward world normal n satisfying n.z > 1e−9, take a world vertex v of that face and compute Z_face = v.z − (n.x(X − v.x) + n.y(Y − v.y))/n.z. Use the minimum depth and its face normal, keeping the first face in projection order on a tie. For a convex solid these planes give the front surface. For any set of planes the rule takes their lower envelope, extending each plane beyond its face. With no qualifying face use Z = Oᵣ.z and normal [0,0,1].

Finally clamp Z to the solid's own rest depth range: the world centre's z ± the largest stretched radius for a sphere or ellipsoid, the ends' z range widened by ρ for a capsule, and the z range of its world vertices for a box or planes. The normal is not changed. Past the outline the front surface's continuation can run steeply away from the viewer, and an unclamped depth there would throw a far point a long way for a small turn. With the clamp a point moves at most as far as one at the solid's own depth.

Strokes that overlap should ride one solid. Two neighbours lifted onto different surfaces sit at different depths, and a turn moves them by different amounts, so a seam opens between them. The animated Milkmaid lays her face and her cap on one rounded mass for this reason. Paint under a moving part what its motion uncovers: a stroke that is not attached does not move, and nothing fills the place a carried stroke leaves.

For the fade, take the arithmetic mean of the rest path points in canvas pixels. Lift this anchor and take its unit rest world normal nᵣ. Rotate it to nₜ = Wₜ Wᵣᵀ nᵣ. With margin 0.2 set f = clamp((nₜ.z + 0.2)/(nᵣ.z + 0.2), 0, 1). Multiply the stroke opacity by f²(3 − 2f).

In Rust, `Program::expand_at(t)` returns the carried passes, `frame_count()` gives n and `frame_time(k)` gives k / fps. Without a timeline these give the static expansion, one frame and time zero. On the same target `render_at(&program, t)` gives exactly the RGB bytes of rendering the program printed by `expand --at t`.

## Rendering and commands

The renderer always calls `keep_wet` before laying paint. Overlapping pieces of one sweep cover each pixel once, including when the brush has zero `wet`, and so does a path that crosses itself: for two coats, lay two strokes. A pass with `dry` set dries all open paint before its first stroke. A frame shows the lit canvas at a whole-stroke boundary.

In Rust, `Program::from_json` validates the document. `Program::expand` returns named passes of resolved brushstrokes, and `Program::expanded_program` gives their serializable program. `render` returns the final RGB buffer and counts. `render_with` also sends a frame after every pass, with `after_pass` set to its name. An optional positive interval requests another frame after each multiple of that many strokes, with `after_pass` set to `None`. If both coincide, the interval frame comes first. Each frame carries the cumulative `strokes_laid` and its own lit `rgb` bytes.

```sh
brushworks expand program.json [--at t]
brushworks render program.json --out out.png [--at t] [--thumbnail | --crop x0,y0,x1,y1]
brushworks render program.json --out out.png --passes passes --reveal reveal --frames 12
brushworks animate program.json frames [--first K] [--last K]
brushworks sheet program.json sheet.png --height 240
brushworks lint program.json --focus 350,200,820,810
brushworks figure program.json [--json] [--sheet out.png [--under image] [--crop x0,y0,x1,y1] [--zoom N]] [--painted image] [--drawn points.json]
```

`render` saves the painting in the just-works store ([docs/store.md](../../../docs/store.md)) as `brushworks.render`
(`render.png`, with `passes/` and `reveal/` when asked) and prints its statistics with its `id`; the same render
again finds it there. `--out` also writes the PNG (and `--passes`, `--reveal` their frames), `--no-store` only
that. A program argument also takes an id or `@name`; `list`, `show`, `export`, `rm`, `name` and `keep` manage
the renders.

`expand` prints a complete, pretty-printed program. All items become explicit strokes, with hex colours, concrete brush settings and inline clips. The palette, brush and region maps are empty. The output omits `figures`, `timeline`, `id` and `on`. The title, notes, canvas and pass structure are preserved. Rendering this JSON gives the same RGB bytes as the source on the same target.

By default `expand`, `render`, `sheet`, `lint` and `figure` use the static painting at the authored pose. On `expand` and `render`, `--at` takes finite seconds and evaluates the timeline. It combines with pass and reveal output. `animate` requires a timeline and writes frames from first through last inclusive, defaulting to the entire range 0 through n − 1. Files are named `f00000.png`, `f00001.png` and so on, using the frame index even for a partial range. Each frame prints one render JSON line with the additional fields `frame` and `t` in seconds.

`render` writes an 8-bit RGB PNG. Its one line of JSON reports `brushstrokes`, engine `pieces`, `passes`, `width`, `height`, `render_ms` (elapsed milliseconds for expansion, laying and lighting), `rgb_sha256` (SHA-256 of the raw row-major RGB bytes) and the compile-time `target` triple. The optional pass directory receives `01-<name>.png`, `02-<name>.png` and so on. Slashes, backslashes and control characters in names become underscores.

`--reveal` takes a directory and requires `--frames N` with positive N. Frame k shows the canvas after `ceil(k × brushstrokes / N)` strokes. Files start at `frame-001.png` and the last equals the final canvas. Counts may repeat when N exceeds the stroke count. An empty painting shows its ground in every frame.

`lint` lays the program as `render` does, writes no image, and warns where it breaks a rule in [principles.md](principles.md): a light laid at `wet` up to 0.4 into open paint at least 20 L* darker, over at least a third of its footprint, that lands at least 5 L* below its own colour and still shows in the finished painting (`light-into-open-dark`); the lightest quarter of the paint (by its colour's L*) less than 1.5 times as thick as the darkest quarter, measured inside `--focus` when one is given, or the focus less than 1.5 times as thick as the rest (`thickness-inverted`); a `carry` stroke at least 12 px wide whose colour steps by more than ΔE 3 from one piece to the next (`carry-rungs`). `--focus` takes a region name or a box `x0,y0,x1,y1`. Each warning names the item (`passes[3].items[12]`), a position, a suggested fix, that fix's risk and the principle; `--json` prints the same as JSON with the thickness ratios. It always exits 0: its warnings are advice.

`sheet` places one scaled image per pass from left to right, preserving aspect ratio and separating panels with 8 px of the resolved ground colour. Height defaults to 240 px and must be a positive integer. A sheet needs at least one pass.

`figure` prints each pose, fit RMS and residuals, and each visible face's region, class, k and planned L*. `--json` prints the full reports. With a canvas-sized `--painted` image, `painted_l` is the mean pixel L* weighted by the face mask's pixel-centre coverage. A hidden face or a face with zero sampled coverage has a null measurement. `--drawn` checks a painting's drawing against the construction: it reads `{figure: {landmark: [x,y]}}`, points placed where the painting puts each feature, and reports for each the `error` (drawn minus the construction's projected landmark) and `distance` in px, with their `rms`, as each report's `drawing` in `--json` and in the summary. The sheet marks each drawn point with an orange cross joined to the construction's point.

`--sheet` writes a construction PNG over the canvas-sized `--under` image or the resolved ground colour. Crop to integer canvas bounds (default whole canvas), then resize with Lanczos3 at positive integer zoom (default 2). Overlay in screen pixels using sRGB blending and polygon coverage with 0.75 px feather. In far-to-near order, fill visible faces at alpha 0.18 in light `#ffd27a`, half-tone `#7fbf7f` or shadow `#6a78d8`, and outline each in 1 px `#3a2410` at alpha 0.8. Round-solid outlines are 1 px `#c8281e` at 0.6 and guides are 2 px `#e0281e` at 0.9. Landmarks are magenta 24-sided discs of radius 3 px. Placed fit points have cyan crosses with 6 px arms of width 2 px and a 2 px yellow line to each fitted point. With `--painted`, show available planned and measured L* as adjacent 10 × 10 px neutral-grey squares at the face centroid, planned on the left and measured on the right, with 1 px black borders.

Checked-in paintings live in `docs/paintings/<name>/program.json`. Their sibling `replay.json` records `target`, `rgb_sha256`, `brushstrokes`, `width` and `height` from a render. Replay always verifies counts and dimensions. A matching build target also verifies the stored hash. On another target it compares two local renders byte for byte.

## Example

```json
{
  "format": "brushworks-program/1",
  "title": "Reeds at dusk",
  "notes": ["Two layers share the same shoreline."],
  "canvas": {"width": 144, "height": 96, "ground": "linen"},
  "palette": {
    "linen": "#d9d2c0",
    "blue": "#2d5fa8",
    "ochre": "#e3b54b",
    "shallows": {"mix": [["blue", 2], ["ochre", 1]]}
  },
  "brushes": {
    "broad": {"tool": "filbert", "load": 1.2},
    "tip": {"tool": "round", "pickup": 0.8}
  },
  "regions": {
    "water": {"points": [[0, 42], [144, 35], [144, 96], [0, 96]], "feather": 2}
  },
  "passes": [
    {"name": "water", "items": [
      {"fill": {"seed": 3, "region": "water", "brush": "broad", "width": 14, "spacing": 10,
                "length": 36, "colors": [["blue", 1], ["shallows", 3]], "angle": 2, "angle_jitter": 4, "wobble": 2}},
      {"stroke": {"seed": 17, "brush": "broad", "load": 1.6, "wet": 0.3, "pickup": 0.8,
                  "path": [[12, 52], [67, 41], [126, 43]], "widths": [4, 8, 3],
                  "color": "blue", "alt": "linen", "carry": "shallows", "clip": "water"}}
    ]},
    {"name": "reeds", "dry": true, "items": [
      {"scatter": {"seed": 4, "region": "water", "brush": "tip", "spacing": 16, "size": [3, 6],
                   "aspect": [1.5, 2.7], "flow": [[18, 64, 65], [130, 50, 95]], "angle_jitter": 8,
                   "bend": [-0.2, 0.2], "density": 0.6, "color": "ochre"}}
    ]}
  ]
}
```

The water fill can take a different mix of touches near the shore and in the foreground. This fill uses the same region, brush and palette as the example above.

```json
{"fill": {"seed": 3, "region": "water", "brush": "broad", "width": 14,
          "colors_by": {"reach": 36, "places": [
            {"at": [72, 45], "colors": [["shallows", 3], ["ochre", 1]]},
            {"at": [72, 82], "colors": [["blue", 3], ["shallows", 1]]}
          ]}}}
```

### Crossed fills on a dome

The first fill lays warm strokes along the normals of ellipses centred above the crown at `[120,24]`. The second crosses them with cooler strokes tangent to the same ellipses. Both thin out across the dome's 10 px feather.

```json
{
  "format": "brushworks-program/1",
  "canvas": {"width": 240, "height": 170, "ground": "#aaa99b"},
  "regions": {"dome": {"points": [[28,142],[39,104],[66,72],[95,57],[120,52],[145,57],[174,72],[201,104],[212,142]], "feather": 10}},
  "passes": [{"name": "dome", "items": [
    {"fill": {"seed": 3, "region": "dome", "tool": "filbert", "color": "#caa781", "width": 10,
              "field": {"radial": [120,24], "squash": 0.6}, "follow": true, "edge": "lost"}},
    {"fill": {"seed": 7, "region": "dome", "tool": "filbert", "color": "#959ab0", "width": 5, "length": 40, "spacing": 12,
              "field": {"around": [120,24], "squash": 0.6}, "follow": true, "edge": "lost"}}
  ]}]
}
```
