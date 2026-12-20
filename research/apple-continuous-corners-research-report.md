# How Apple Draws a Rounded Rectangle's Corners

### Geometry, implementation evidence, and why the result is perceived as premium

**Research report · 20 December 2026**

**Scope:** the 2D silhouette of rounded rectangles in Apple's software platforms (iOS, iPadOS, macOS), including app-icon masks. This is an independent review of public documentation, reverse-engineering work, and a numerical audit of a published cubic-Bézier reconstruction. It is not a disclosure of Apple's private source code.

---

## Executive summary

- **Apple's "continuous" corner is not a quarter circle.** In SwiftUI, `RoundedRectangle(cornerRadius:)` defaults to `.continuous`; Core Animation exposes `CALayer.cornerCurve = .continuous`. Apple's own documentation calls the result "Continuous curvature rounded rect corners," as opposed to "Quarter-circle rounded rect corners" for `.circular`.[1][2][3]
- **It is also not, as far as the evidence shows, an exact Lamé superellipse.** The popular "squircle = $x^4+y^4=r^4$" story is an approximation. Figma tested every exponent and found a systematic discrepancy with the iOS icon; independent pixel comparisons found that Apple's shape matches neither a circular arc nor a best-fit superellipse exactly, but is reproduced by a composite cubic-Bézier path.[8][11]
- **The best-supported implementation model is a small spline, not one elegant equation.** Reverse engineering of UIKit's public `UIBezierPath` output, from 2013 through 2026, converges on the same construction for a roomy rectangle: each corner is **three cubic Bézier segments**, with normalized control points scaled by the requested corner radius $r$. Straight edges meet the first and last segments; the corner consumes $1.528665r$ along each adjacent edge.[10][11][12]
- **What the spline actually does is ease the shoulders.** My double-precision evaluation of those constants shows curvature starting at exactly zero on the straight edge, rising through about $0.38/r$ halfway along the first segment to roughly $0.75/r$, then stepping to a nearly constant $\approx1.07/r$ around the middle, and unwinding symmetrically. A circular corner would jump instantly from $0$ to $1/r$.[11]
- **The silhouette is subtler than the mythology suggests.** At the same nominal $r$, over the angular span covered by an ordinary radius-$r$ quarter circle, the reconstructed Apple-style outline stays within about $0.014r$ of that circle; at $r=24$ px that is about one-third of a pixel. It does not become a visibly squarer superellipse. The refinement is concentrated in *how curvature is distributed*, a second-order property that becomes perceptible through smooth contours and, especially, through highlights and shadows.[11][13]
- **"Continuous curvature" is a design description, not a mathematical guarantee about the exported path.** If the published constants are exact, the exported spline has small tangent breaks of about $2.45^\circ$ and curvature steps at its two internal joins. It is far smoother than a circular corner's $0\to1/r$ cliff, but it is not strictly $G^2$ (or even exactly $G^1$ at those joins). Native rendering can differ from the exported path at very high magnification.[13]
- **The premium feeling comes from more than the spline.** The geometric contribution is a softer, more organic hand-off from straight to curved. The larger contribution is systemic: the same shape language across hardware bezels, icons, windows, sheets and controls; concentric nesting; precise antialiasing; controlled materials and highlights; and Apple's consistent, restrained application. These are reasonable design explanations, not proof that a particular curve causes a neurological "luxury" response.

---

## 1. What Apple actually exposes to developers

| Layer / framework | Public interface | What Apple documents | Notes |
|---|---|---|---|
| **SwiftUI** | `RoundedRectangle(cornerRadius: CGFloat, style: RoundedCornerStyle = .continuous)` | `.circular` = "Quarter-circle rounded rect corners"; `.continuous` = "Continuous curvature rounded rect corners." Introduced iOS 13 / macOS 10.15. | The default for this initializer is already `.continuous`.[1][2] |
| **UIKit path drawing** | `UIBezierPath(roundedRect:cornerRadius:)` | A convenience initializer for a rounded-rectangle path.[14] | The public documentation does not spell out the spline. PaintCode and others measured that its output changed in iOS 7 from the circular form to the new, eased form.[10][11] |
| **Core Animation** | `layer.cornerRadius`, `layer.cornerCurve: CALayerCornerCurve` | The two documented constants are `.circular` and `.continuous`; available iOS 13+, macOS 10.15+. | This is the opt-in route for layer backgrounds, borders and masks. It is not the same API as a quarter-circle Bézier path. By default `cornerRadius` affects the layer's background and border; clipping layer contents needs `masksToBounds = true`.[3][4] |
| **App icons** | Square, unmasked artwork supplied to the system | "The system masks all layer edges to produce an icon's final shape." | Apple's current guidance explicitly says not to pre-round icon layers.[5] |
| **Nested shapes** | `ConcentricRectangle` and container-relative corner styles | Computes a rectangle's corners relative to the containing shape's corners. | Introduced in the iOS 26 / macOS 26 generation. A corner is concentric when it shares a common center with the adjacent container corner.[6] |

A typical explicit request in native code is therefore:

```swift
// SwiftUI shape
let card = RoundedRectangle(cornerRadius: 20, style: .continuous)

// UIKit / AppKit layer
view.layer.cornerRadius = 20
view.layer.cornerCurve = .continuous
view.layer.masksToBounds = true
```

Apple's Human Interface Guidelines for app icons explain the intended unity directly:

> "In iOS, iPadOS, and macOS, icons are square, and the system applies masking to produce rounded corners that precisely match the curvature of other rounded interface elements throughout the system and the bezel of the physical device itself."[5]

That sentence is official and important: the goal is **one curvature language shared by hardware bezel, icon mask and interface chrome**, not merely a nice isolated corner.

---

## 2. The geometry: what a normal rounded corner lacks

Let a plane curve be $\mathbf p(t)=(x(t),y(t))$. Its signed curvature is

$$
\kappa(t)=\frac{x'(t)y''(t)-y'(t)x''(t)}{\bigl(x'(t)^2+y'(t)^2\bigr)^{3/2}}.
$$

Curvature measures how quickly the **direction** of travel is turning per unit distance. A straight line has $\kappa=0$. A circle of radius $r$ has constant curvature $\kappa=1/r$; its radius of curvature is $r$.

Geometric continuity is conventionally graded:

| Grade | What matches at a join | Everyday meaning |
|---|---|---|
| $G^0$ | Position | The pieces touch; a visible kink may remain. |
| $G^1$ | Tangent direction | The path has no corner, but the rate of turning may change abruptly. |
| $G^2$ | Curvature as well as tangent | The bend itself changes smoothly. |

### 2.1 The ordinary rounded rectangle is $G^1$, not $G^2$

A conventional rounded rectangle glues a quarter-circle arc directly to each straight edge. At the tangent point both sides have the same tangent direction, so the join is $G^1$. But curvature jumps discontinuously:

```
straight edge             circular arc              straight edge
κ = 0        ─────────►   κ = 1/r       ─────────►  κ = 0
                         (constant)
```

In a “steering wheel” analogy used by Figma, the wheel is straight, then is instantly wrenched to a fixed turn, held, and instantly released.[8] The outline is already visually smooth. What is not smooth is the **change of bend**.

This is also why it is imprecise to call the circular corner's curvature jump a “$G^1$ discontinuity.” Its tangent is continuous; it is the second-order quantity, curvature, that jumps.

### 2.2 The continuous-corner idea

A continuous-curvature corner keeps the same tangent joins with the straight edges, but asks curvature to start at zero, rise gradually, hold near a maximum through the tight part of the corner, then fall gradually back to zero. Figma's measured curvature plot of the iOS icon shows exactly that qualitative story: it "ramps up, flattens in the middle, and then ramps back down," although the real plot is somewhat jagged.[8]

Because curvature integrated over arc length equals total turning angle, a right-angle corner still turns through $\pi/2$. Smoothing does **not** add turning. It redistributes the same $\pi/2$ turn over a longer, gentler run-in and run-out.[8] That is the central geometric insight: the corner is not primarily "rounder"; it is **introduced and withdrawn more gradually**.

---

## 3. The tempting answer that is not quite right: a superellipse

A superellipse (Lamé curve) has the implicit equation

$$
\left|\frac{x}{a}\right|^n+\left|\frac{y}{b}\right|^n=1.
$$

For $n=2$ this is an ellipse (a circle when $a=b$). For $n>2$ the curve bulges toward the corners of its bounding rectangle; as $n\to\infty$ it approaches a sharper and sharper rectangle. The special case $x^4+y^4=r^4$ is the strict mathematical "squircle" with exponent $4$. Such curves can have curvature zero at the ends of a quarter turn and a smooth peak in between, so they are a natural first guess for Apple's shape.[8][11]

The guess is visually close, and it is still repeated as fact. The better evidence says it is only an approximation:

1. **Figma's investigation.** Early suggestions used $n=5$. Figma reports that for *every* choice of $n$ there remained "a small but systematic discrepancy" with the actual icon. It describes the exact-superellipse idea as elegant but "fundamentally incorrect." It also notes that the real object was a patchwork of Bézier curves, and that flattening the aspect ratio made the real iOS shape change abruptly into a different kind of shape—something a single superellipse formula does not explain.[8]
2. **Mike Swanson's fit.** Starting from control points reverse-engineered from `UIBezierPath`, he used a genetic algorithm against the iOS 7 iPad icon mask. It improved his icon fit, but did not add or remove points from the Bézier structure; he concluded that the icon mask was not exactly the ordinary UI rounded rectangle and suspected further tuning.[9][8]
3. **Liam Rosenfeld's pixel comparison (2021).** Drawing candidate masks behind and in front of a 1024 × 1024 macOS Big Sur icon mask and counting peeking pixels:[11]

   | Candidate shape | Best setting | Pixels differing |
   |---|---:|---:|
   | Circular rounded rectangle | rounding 45.5% of half-side | 322 |
   | Superellipse | $n=5.2$ (best fit) | 1,365 |
   | Continuous rounded rectangle rebuilt from UIKit's cubic path | rounding 45% of half-side | **0** |

   Thus a genuine superellipse was not even as close as a fitted circle; the cubic structure matched the template exactly in that test. A circular arc beats an $n=5.2$ superellipse here because Apple's real curve is much closer to a subtly eased circle than to a visibly fatter Lamé curve.

**Conclusion:** "squircle" is a useful umbrella nickname, but it is not the name of one equation Apple evaluates. In Apple's documentation the precise term is **continuous curvature**; the implementation evidence points to a spline built from cubic Béziers.

---

## 4. The implementation evidence: three cubics per corner

### 4.1 How this was learned

Apple does not publish the constants. The geometry below comes from observing the public GPU-independent vector output of `UIBezierPath(roundedRect:cornerRadius:)` and related public paths.

- **2013 — PaintCode / PixelCut** extracted path elements with `CGPathApply`, observed that control points were constants multiplied by the corner radius, published an open-source reimplementation, and found that a small parameter change could abruptly change even the number and types of path elements.[10]
- **2013 — Mike Swanson** reverse-engineered values from `UIBezierPath`, fitted the icon mask with genetic algorithms, and found that the same Bézier topology explained both UI controls and icons, with the icon mask somewhat different numerically.[9]
- **2018 — Daniel Furse at Figma** surveyed that work, plotted the real corner's curvature, and wrote that "the iOS corner only uses three" Bézier curves; the curvature has a ramp, a plateau and a ramp-down. His own shipping solution is a different, deliberately parameterizable construction discussed in §7.[8]
- **2021 — Liam Rosenfeld** read back the actual line and cubic elements emitted by `UIBezierPath` on iOS, normalized every coordinate by $r$, and published code reproducing those constants on macOS. His output is the precise source of the table below.[11]
- **2026 — an independent NativeScript engineering issue** publishes the same rounded normalized controls and the same $1.528665$ expansion factor and reports the public path as matching them.[12] A separate geometry study by CubeRoot again lists the same constants.[13]

The convergence across independent observers and OS generations is strong evidence that this is the shape the public UIKit path really uses for ordinary, roomy rectangles. It is **not** a statement that Apple's private GPU or Core Animation rasterizer is byte-for-byte this code path. CubeRoot's high-magnification tests even found small differences between the exported SwiftUI path and direct native rasterization.[13]

### 4.2 The spline

Use coordinates normalized by the requested radius $r$. Focus on the top-right corner, with the origin at the would-be sharp corner, $u$ measured **leftward from the right edge**, and $v$ measured **downward from the top edge**. Traverse clockwise from the top edge toward the right edge.

Let

| Symbol | Value | Meaning in the table below |
|---|---:|---|
| $E$ | 1.528665 | tangent point on the top edge: $(E,0)$ |
| $A$ | 1.08849296 | near control coordinate on the axis |
| $B$ | 0.86840694 | second axis control coordinate |
| $D$ | 0.63149379 | large off-axis endpoint coordinate |
| $I$ | 0.07491139 | small off-axis endpoint coordinate |
| $N$ | 0.16905956 | small middle control coordinate |
| $Q$ | 0.37282383 | large middle control coordinate |

All coordinates below are in units of $r$; multiply by $r$ for pixels or points.

| Segment | Start | Control point 1 | Control point 2 | End |
|---|---|---|---|---|
| **S1** — upper shoulder | $(E,\,0)$ | $(A,\,0)$ | $(B,\,0)$ | $(D,\,I)$ |
| **S2** — middle turn | $(D,\,I)$ | $(Q,\,N)$ | $(N,\,Q)$ | $(I,\,D)$ |
| **S3** — lower shoulder | $(I,\,D)$ | $(0,\,B)$ | $(0,\,A)$ | $(0,\,E)$ |

Each is an ordinary cubic Bézier, evaluated as

$$
\mathbf P(t)=(1-t)^3\mathbf P_0+3(1-t)^2t\,\mathbf P_1+3(1-t)t^2\mathbf P_2+t^3\mathbf P_3,\qquad t\in[0,1].
$$

The full outline proceeds: straight line along the top → S1 → S2 → S3 → straight line down the right edge → mirror construction for the other three corners. Mirroring the normalized points across the appropriate axes gives all corners.[11]

Two immediate consequences:

1. **The corner is asymmetric in formula but symmetric in result.** S3 is the reflection of S1 across the diagonal, and S2 swaps each control's coordinates. Several sources round the last decimals slightly differently; the values above come from [11].
2. **The corner reaches $E r \approx 1.529r$ along each edge from the sharp corner.** A normal circular corner of radius $r$ touches its straight edges only $r$ from the corner. This larger footprint is the "expansion factor" of about $1.528665$ reported in [12].

### 4.3 Why the construction produces a soft start

Look at S1. Its start and both controls lie on the top edge: $(E,0)$, $(A,0)$, $(B,0)$. The first derivative at $t=0$ is

$$
\mathbf P'(0)=3(\mathbf P_1-\mathbf P_0),
$$

which is horizontal, so S1 is tangent to the top edge. The second derivative is

$$
\mathbf P''(0)=6(\mathbf P_2-2\mathbf P_1+\mathbf P_0).
$$

Because all three points lie on the same horizontal line, $\mathbf P'(0)$ and $\mathbf P''(0)$ are parallel; their cross product—the numerator of curvature—is zero. Therefore **the spline leaves the straight edge with zero curvature**. S3 does the same at the right edge by symmetry. Figma describes this collinearity technique as the way its own shoulder curve also starts with exactly zero curvature.[8]

The middle segment S2 then carries the corner through the diagonal with nearly constant curvature. The resulting strategy is: *long, gentle shoulders wrapped around an almost circular center.*

### 4.4 Important qualification: only the roomy-rectangle regime is this simple

Each corner consumes $Er$ from both ends of an edge, so an edge keeps a straight middle section only when its length is greater than

$$
2Er \approx 3.05733r.
$$

PaintCode reported a topology threshold of "around $3.0573299\ldots$" and documented three families: both width and height greater than the threshold, exactly one greater, or neither greater. It warned that the geometry—and even whether a path element is a line or a cubic—can change when dimensions cross these boundaries.[10] Figma similarly observed that flattening the real iOS rectangle abruptly produced a different shape.[8]

So the three-cubic table is the well-behaved regime where there is ample straight edge. It should not be assumed to describe pills, nearly circular squares, or very tightly constrained rectangles without checking the target OS. This is also why a robust independent implementation needs an explicit strategy for tight dimensions rather than blindly mirroring constants past the valid range.

---

## 5. Numerical audit: what the spline actually looks like

I evaluated the published cubics from [11] in double precision with $r=1$, using the formulas above and the curvature formula in §2. The following numbers describe the **published exported-path reconstruction**, not undisclosed Apple internals. CubeRoot's independent measurements on a macOS export agree with the join figures below.[13]

### 5.1 Curvature profile

| Position along the top-right corner | Ordinary circular corner | Apple-style cubic reconstruction |
|---|---:|---:|
| On the straight edge, just before the join | 0 | 0 |
| At the tangent join | jumps immediately to $1.000/r$ | 0, rising smoothly |
| S1 at $t=0.25$ / $0.50$ / $0.75$ | $1.000/r$ throughout | $0.117/r$ / $0.376/r$ / $0.684/r$ |
| S1 maximum near $t\approx0.895$ | $1.000/r$ | $\approx0.753/r$ |
| At S1→S2 join, immediately before | — | $\approx0.716/r$ |
| At S1→S2 join, immediately after | — | $\approx1.071/r$ |
| S2 at the diagonal $t=0.5$ | $1.000/r$ | $\approx1.073/r$ |
| Peak curvature | $1.000/r$ | $\approx1.075/r$ at S2 $t\approx0.815$ |
| Radius of curvature at the peak | $r$ | $\approx0.931r$ |

The last rows matter. Apple's shape does **not** make the tight part of the corner gentler. Its middle is essentially as tight as a circle, even a fraction tighter. The softness comes entirely from the **shoulders**: curvature climbs from zero over a long distance and reaches the tight plateau only gradually. Compared with the circular corner's sudden $0\to1/r$ step, the shoulder first rises to around $0.75/r$, then takes a smaller step to around $1.07/r$ for the central turn.

The profile is therefore not the mathematically ideal linear ramp of curvature. Figma called the real plot "quite jagged," with a ramp, a flattened middle and a ramp-down, and explicitly noted the tradeoff between a perfect curvature plot and using only a few Bézier segments. A perfectly linear curvature ramp integrates to a clothoid (Euler spiral) involving Fresnel integrals; Figma tried that ideal and rejected it as impractical for a design tool.[8] Apple's public spline is best understood as a compact, production-friendly approximation of the idea.

### 5.2 How different is the silhouette?

I compared the reconstructed cubic corner with the ordinary quarter circle of the **same** radius $r$, centered at $(u,v)=(r,r)$. Radial comparisons below are restricted to the quarter circle's angular span—the part of the cubic with $u\le r$ and $v\le r$. The Apple-style shoulders continue beyond that span as long, shallow tails approaching the straight edges (out to $u=rE$ or $v=rE$); those tails have no counterpart on a radius-$r$ quarter circle and are not what the radial-deviation numbers measure.

| Metric | Value for the cubic reconstruction | Visual scale |
|---|---:|---|
| Boundary point on the diagonal, measured from the sharp corner | $0.291507r$ | Circular value: $(1-1/\sqrt2)r=0.292893r$ |
| Equivalent radius of a circular corner through that diagonal point | $\approx0.9953r$ | Almost the same nominal radius |
| Largest outward deviation from the circle, near the middle | $\approx+0.00196r$ | About $0.2\%$ of $r$ |
| Largest inward deviation from the circle, on the shoulders | $\approx-0.01380r$ | About $1.4\%$ of $r$ |
| Maximum absolute radial deviation over the shared angular span | $\approx0.0138r$ | At $r=16$: $0.22$ px; $r=24$: $0.33$ px; $r=32$: $0.44$ px; $r=100$: $1.38$ px |

So, over the quarter turn that both shapes share, the Apple-style curve hugs the ordinary radius-$r$ circle remarkably closely. It lies slightly inside that circle over most of the shoulder and bulges infinitesimally outside it near the diagonal. Its distinctive long, low-curvature tails extend the corner's footprint along the edges without pushing the silhouette far from the circle. It is **not** a simple "fatter" superellipse. One can see why careful observers call the difference slight: at common control radii the geometric displacement is subpixel, while at icon-mask or hero-card scales it becomes a visible but still restrained reshaping.

The distinction between the two shapes lives mainly in the **derivatives**, not in gross position. That is exactly the kind of detail that can read as "more considered" without looking like a different shape.

### 5.3 Is it mathematically $G^2$? Not exactly in the exported path

At the straight-edge junctions, tangent direction matches and curvature is zero on both sides: those joins are at least $G^2$-like in the sense that curvature approaches zero.

At the two internal joins the published constants do not give exact matching. From the one-sided derivatives:

| Join | Tangent heading just before | Tangent heading just after | Tangent gap | Curvature before → after |
|---|---:|---:|---:|---:|
| S1 → S2 at $(D,I)$ | $162.453^\circ$ | $160.000^\circ$ | $2.453^\circ$ | $0.716/r \to 1.071/r$ |
| S2 → S3 at $(I,D)$ | $110.000^\circ$ | $107.547^\circ$ | $2.453^\circ$ | $1.071/r \to 0.716/r$ |

CubeRoot, using a macOS 27 SwiftUI export at $r=24$, independently reports a first-to-second join tangent difference of $\approx2.453240^\circ$ and one-sided curvatures of $0.02985295$ and $0.04464430$. Multiplied by $r=24$, these are $0.71647$ and $1.07146$—the same values as my evaluation of [11].[13]

In strict differential geometry the exported cubic path is position-continuous at those joins but not exactly tangent-continuous, and certainly not curvature-continuous. This does not mean the widely reported softness is imaginary. It means:

- "continuous curvature" is Apple's **API name and design characterization**, not a published theorem that every exported segment is exactly $G^2$;
- the spline is a low-segment-count approximation, with visible-to-mathematics but normally invisible-to-eyes imperfections;
- the native renderer's internal contour may differ somewhat from the public exported path. CubeRoot measured such differences at 3×, 12× and 24× magnification, while circular controls matched exactly; the discrepancy was not fully separable from antialiasing and is not evidence of a dramatic visible defect.[13]

**Balanced verdict:** Apple chooses a small cubic spline that captures the *perceptual policy* of continuous curvature—zero curvature at the straight edge, gently increasing bend, rounded center, symmetric exit—without paying the cost or complexity of an exact clothoid or arbitrary-degree surface. Calling it simply "a G2 superellipse" is wrong in two ways: not a superellipse, and not exactly G2 as exported.

---

## 6. Why does it feel more premium?

There is no public controlled study from Apple showing that a particular curvature profile produces a measured "premium" response. What follows separates defensible geometry and design-system facts from perceptual interpretation.

### 6.1 The bend is introduced softly rather than snapped on

The ordinary corner is a straight line that is suddenly forced to turn at its maximum rate. The continuous form eases into the bend and eases out. Figma's description is the clearest designer's statement of the effect:

> "The curvature of a squircle's perimeter is continuous, whereas a rounded square's is not. This may seem trivial … but subconsciously it really makes a big impact: a squircle doesn't look like a square with surgery performed on it; it registers as an entity in its own right, like the shape of a smooth pebble in a riverbed, a unified and elemental whole."[8]

PaintCode's account of the iOS 6→7 change likewise describes the old circular construction as producing a subtle "hump" where arc meets straight line, and the new shape as more organic and free of that effect.[10] These are expert perceptual judgments, not proof of a universal law, but they agree on the mechanism: the eye is responding to the **hand-off** between edge and arc, not just to the radius.

Why would a second-order change matter? In physical industrial design, highlights are a sensitive visualization of curvature: as reflected light sweeps over a surface, a curvature discontinuity can make the highlight band kink, break or flare. Figma points to the corners of a MacBook or a glossy earbud case under a desk lamp, where curvature continuity helps prevent "harshly contrasting highlights."[8] In flat 2D UI the same outline is often a single fill color, so the effect is subtler; it becomes more visible with strokes, gradients, translucency, shadows and specular highlights. Apple's current icon guidance explicitly ties unmasked, cleanly shaped layers to the quality of system-drawn highlights and shadows, warning that pre-masked layers "negatively [impact] specular highlight effects and make edges look jagged."[5]

The shape therefore earns its keep at large radii, at high pixel densities and on premium-feeling materials that show light. At small sizes the geometric difference may be below a pixel; good antialiasing then matters more than the exact spline.

### 6.2 The center stays confident; the shoulders do the work

A common misconception is that Apple's corners feel refined because they are simply softer or rounder. The audit says otherwise: the middle curvature is about $1.07/r$, slightly tighter than a circle of radius $r$. The shape keeps a taut, round center but approaches it gradually. That combination—**firm middle, yielding shoulders**—is part of why it can read as both softer and more composed than a plain arc. It is not floppy or inflated; it is the same rounded-rectangle idea with its abrupt transitions sanded down.

The effect is intentionally subtle. Figma found that $n=5$ looked close but not right, and chose parameter $\xi\approx0.6$ as "just about nail[ing] the iOS shape" for its own curve family.[8] The premium impression is not produced by exaggeration. It comes from a small refinement repeated consistently.

### 6.3 The shape is part of a coherent system

This is the most important non-magical explanation. Apple does not merely place one nice curve on a button. Its guidelines describe icon masks matching the curvature of **other interface elements and the physical device bezel**.[5] Concentric geometry makes inset corners share centers with the shapes around them; SwiftUI added a dedicated `ConcentricRectangle` so custom views can adapt automatically instead of hard-coding radii. Apple's documentation gives the example of Notes' format sheet whose bottom corners are concentric with the device and whose top corners keep a fixed radius.[6]

In June 2025 Apple described the Liquid Glass redesign as harmonizing iOS, iPadOS, macOS, watchOS and tvOS, with controls that "fit perfectly concentric with the rounded corners of modern hardware and app windows," dynamically morphing, and using real-time specular highlights and refraction.[7] Regardless of whether one likes that visual style, the strategy is clear: curvature is a **system-level relationship**, not a local decoration.

Why does coherence read as premium? A viewer's visual system does not evaluate one corner in isolation. If an icon, the sheet beneath it, the hardware edge and the toolbar share related curves, the whole surface looks deliberate and calm. When two nested rectangles use the same radius at different sizes, or when a circular control sits in a continuous corner without concentric adjustment, the mismatch creates visual friction. Apple's investment in concentric APIs and automatically calculated radii addresses that larger problem. Copying only the cubic curve while ignoring nesting and consistency captures a small fraction of the effect.

The ordinary circular corner is not forbidden in Apple's system. `.circular` remains a first-class option, and circles, capsules and true round controls have their own roles. The premium look is not "continuous everywhere"; it is using the appropriate geometry deliberately and consistently.

### 6.4 Craft beyond the outline

Several other factors contribute and are easy to mistake for the curve itself:

- **Rasterization quality.** A mathematically smooth curve still looks cheap if it is jagged, muddy, asymmetrically snapped or inconsistently antialiased across DPI. Apple's native frameworks handle this; the geometric elegance is only the input. In the iOS 7 era, PaintCode explicitly emphasized Retina rendering and open-sourced a mac rendering route. Today, HIG warns that poor pre-masking makes edges look jagged.[5][10]
- **Optical alignment and proportion.** Radius relative to element height, padding, label baseline, icon weight and negative space matters more than a one-pixel silhouette difference. A continuous corner with wrong proportions can look inflated; a circular corner with excellent proportions can look excellent.
- **Material, depth and motion.** Current Apple icons, controls and windows combine shape with shading, translucency, specular highlights and fluid resizing. Apple says its icons use layered effects that respond to the environment, and that cleanly supplied layers let those effects work; the shape is the substrate for these dynamic cues.[5][7]
- **Restraint and repetition.** Consistent radii, typography, spacing and motion signatures across thousands of touchpoints build familiarity and perceived reliability.
- **Brand halo.** Apple has taught users for more than a decade that this curvature language signals its products. Some of the felt "premium" is association, not optics. That does not make the geometry meaningless; it means the geometry alone cannot reproduce the whole brand effect.

**Reasonable bottom line:** Continuous curvature is a genuine, small, carefully chosen geometric refinement that plausibly makes a corner feel softer and more unified, especially under light. The "Apple premium" is that refinement multiplied by system-wide consistency, optical craft and brand. The spline is necessary to the story but far from sufficient.

---

## 7. Practical implementation guidance

### 7.1 On Apple platforms

Use the public APIs rather than private selectors: SwiftUI's continuous `RoundedRectangle` (already the default for the standard initializer), or `CALayer.cornerCurve = .continuous` with the required clipping, or system-supplied controls and concentric shape APIs. Do not pre-round app icon layers or ship private `continuousCorners`-style calls. They are brittle across OS versions and can be rejected.

When a large shape is clipped by a continuous container, prefer the system's concentric APIs rather than copying the same radius into every child. For pure circles, concentricity means $r_{\text{inner}}\approx r_{\text{outer}}-\text{inset}$; Apple's `ConcentricRectangle` generalizes the idea to mixed and continuous corners automatically.[6]

### 7.2 In a custom cross-platform renderer

There are three main options, and they should not be confused with one another:

| Approach | What it is | Fidelity to Apple | Best use |
|---|---|---|---|
| **Ordinary circular arc** | Line + quarter circle(s) | Different curvature profile; no eased shoulder | Small controls where the difference is subpixel; simple cross-platform consistency |
| **Lamé superellipse $n\approx4$–$5.2$** | One smooth formula, e.g. polar parametrization or implicit SDF approximation | Visually in the same family, **not** the actual exported Apple curve; typically too square/fat at equivalent settings | A deliberate "soft squircle" aesthetic in your own design system; easy procedural drawing |
| **Figma-style smoothing** | Circular-like center with a parameterized cubic shoulder; $\xi=0$ rounded rect, larger $\xi$ smoother | Figma reports $\xi\approx0.6$ approximates the iOS icon closely, but it is a different, tunable construction | Design tools, arbitrary radii, shapes other than rectangles; when a single smoothing control is desired |
| **Apple-style cubic spline** | Three cubics per corner with constants in §4.2 | Closest to the measured public UIKit/continuous path in the roomy regime | High-fidelity recreation of the Apple look on custom-drawn surfaces; requires care at tight radii and across OS versions |

For the last option in a CPU coverage rasterizer, a practical pipeline is:

1. Work in logical units, convert the requested $r$ to device pixels and choose a policy for tight rectangles and clamped radii. Use the three-cubic construction only where there is enough straight run; otherwise blend toward circular/capsule geometry or use a tested parameterized construction.
2. Emit the straight edges and cubic shoulders as a closed contour, mirroring in a consistent winding direction. Keep the path in floating-point device coordinates until coverage calculation.
3. Flatten each cubic **in device space**, recursively subdividing until the control polygon's deviation from its chord is comfortably below one device pixel. For example, a chord-error tolerance on the order of $0.05$–$0.1$ device pixels is a reasonable starting point for antialiased vector work; this is an engineering choice, not an Apple specification. High-DPI displays and very large radii need more subdivisions; small radii may merge into a single circle-like cap.
4. Feed the resulting polyline through the existing area-coverage rasterizer. Because coverage depends on signed area, dense flattening alone is sufficient for smooth edges only if the sub-polygon error is much smaller than the quantization of the coverage accumulator; verify at extreme DPIs and fractional placements.
5. Test the properties that matter: four-corner symmetry, endpoint/tangent behavior at straight joins, no self-intersection or cusps at tight sizes, monotone coverage without halos, and expected behavior for $r=0$, $r=\min(w,h)/2$, thin rectangles, fractional DPI and clamped radii.

**Relevance to this repository:** at the time of writing, ClaudeSwitch's custom CPU rasterizer in `src/ui/paint.rs` builds `rounded_rect_polygon` from four circular arcs and rasterizes those contours with coverage antialiasing. That is a clean baseline. If a continuous style is ever adopted, it would be safer and more informative to add it as a separate opt-in shape/corner style for surfaces where it is visible (large cards, dialogs, hero panels) and compare rendered output, rather than replacing every small control indiscriminately. Nothing in this research report changes runtime behavior.

---

## 8. Limitations and open questions

- **Apple's private implementation is still private.** The constants and curvature numbers above are reverse engineering of public path output. Apple could use different internal representations in `CALayer`, SwiftUI native rasterization, Icon Composer or future OS versions. The convergence of 2013–2026 results makes the spline a strong model, not an official specification.
- **Exported path ≠ necessarily native pixels.** CubeRoot measured differences between Apple's exported continuous path and native rendering at high magnification. Pixel-exact copying would require measurements on each target OS/display scale.
- **Icon masks may have their own tuning.** Early analyses found asymmetry and a stray tiny straight segment in the UIKit output; Swanson and Rosenfeld found the generic iOS path close to but not identical with app-icon details. Current HIG says the system masks icons, but Apple has not published mask equations.
- **Tight geometry is not fully characterized here.** The clean three-cubic model assumes ample straight edges. The regime switches documented by PaintCode and Figma deserve dedicated testing before use in production for buttons, pills or nearly round squares.
- **The "premium" claim is interpretive.** The geometry and API facts are well supported. The perceptual explanation is a synthesis of expert design commentary and differential geometry; it is not a controlled psychophysical study, and taste varies by culture, context and fashion.

---

## References

All web sources accessed **20 December 2026**. Primary Apple documentation was read from Apple's published documentation data where the HTML page is client-rendered.

1. Apple. **RoundedCornerStyle — SwiftUI.** https://developer.apple.com/documentation/swiftui/roundedcornerstyle
2. Apple. **RoundedRectangle.init(cornerRadius:style:) — SwiftUI.** https://developer.apple.com/documentation/swiftui/roundedrectangle/init(cornerradius:style:)
3. Apple. **CALayerCornerCurve** and **CALayer.cornerCurve — QuartzCore.** https://developer.apple.com/documentation/quartzcore/calayercornercurve and https://developer.apple.com/documentation/quartzcore/calayer/cornercurve
4. Apple. **CALayer.cornerRadius — QuartzCore.** https://developer.apple.com/documentation/quartzcore/calayer/cornerradius
5. Apple. **Human Interface Guidelines — App icons.** https://developer.apple.com/design/human-interface-guidelines/app-icons
6. Apple. **ConcentricRectangle — SwiftUI.** https://developer.apple.com/documentation/swiftui/concentricrectangle
7. Apple Newsroom. **"Apple introduces a delightful and elegant new software design."** 9 June 2025. https://www.apple.com/newsroom/2025/06/apple-introduces-a-delightful-and-elegant-new-software-design/
8. Daniel Furse (Figma). **"Desperately seeking squircles."** 3 April 2018. https://www.figma.com/blog/desperately-seeking-squircles/
9. Mike Swanson (Juicy Bits). **"Unleashing Genetic Algorithms on the iOS 7 Icon."** September 2013. https://blog.mikeswanson.com/unleashing-genetic-algorithms-on-the-ios-7-icon/
10. PaintCode / PixelCut. **"Drawing Code for iOS 7 Rounded Rectangles."** 2013. https://www.paintcodeapp.com/news/code-for-ios-7-rounded-rectangles
11. Liam Rosenfeld. **"My Quest for the Apple Icon Shape."** 12 October 2021. https://liamrosenfeld.com/posts/apple_icon_quest/
12. edusperoni. **NativeScript/NativeScript issue #11452: "corner-shape: squircle renders Apple continuous, not CSS superellipse(2)…".** 25 September 2026. Open engineering issue; measurements and constants are the author's, not maintainer-confirmed. https://github.com/NativeScript/NativeScript/issues/11452
13. CubeRoot. **"Continuous Corners: Geometry and Implementation."** October 2026 research notes. Treated as independent corroboration and as evidence of native-vs-export differences, not as an Apple source. https://cuberoot.me/dev/continuous-corners
14. Apple. **UIBezierPath.init(roundedRect:cornerRadius:) — UIKit.** https://developer.apple.com/documentation/uikit/uibezierpath/init(roundedrect:cornerradius:)

### Note on the numerical audit

The curvature, tangent-gap and silhouette figures in §5 were computed directly from the normalized control points in [11], using exact cubic derivatives and IEEE-754 double precision. Curvature samples were taken over 10,001 parameter values per segment; the diagonal intersection was located by symmetry at $t=0.5$ of S2. Normalized curvatures are converted to physical units by dividing by $r$. The independent measurements in [13] were used only as a cross-check. Those audit results describe the published reconstruction; they are not measurements taken from Apple's proprietary renderer.