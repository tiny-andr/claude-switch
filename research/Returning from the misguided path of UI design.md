# Returning from the Misguided Path of UI Design

*A field guide to recognizing when desktop interface work has drifted away from the platform, and for finding the way back.*

## Abstract

Desktop interface work usually goes wrong gradually. A small visual exception is handled with a small workaround. The workaround creates a side effect, which receives another workaround. Eventually the application has its own window frame, its own interpretation of dragging and resizing, its own display-scaling rules, and its own layout truth. Simple interactions that work reliably in ordinary applications begin to fail only in this one.

The failures look unrelated: flicker while crossing displays, transparent holes after a resize, a window that seems to grow each time it returns to its starting screen, empty space under a form, clipped actions, clicks that miss their target, or carefully shortened copy that still wraps. They often share one cause: the application has taken ownership of a responsibility that belongs to a lower layer, or it has confused two quantities that should have remained separate.

This report abstracts the lessons from that experience. It is written for desktop interface design and engineering in general, not for a particular product or visual style. The central argument is that custom visual design is legitimate, but a custom foundation is expensive. Own the content. Delegate the window. Separate what the content needs from the space it is given. Treat density as an allocation problem rather than a subtraction exercise. Verify against the real renderer and the real window lifecycle, not only against diagrams and estimates.

---

## 1. The character of a misguided path

A misguided path rarely begins with an obviously bad decision. It begins with a reasonable goal pursued at the wrong layer.

A team wants softer corners than the default frame. Then it wants a translucent background. Then it wants a custom title area. Each goal is visual. Each solution moves a little more of the window's behavior into application code. The code is competent, the immediate screenshot improves, and the hidden contract grows.

The contract is the set of ordinary behaviors users expect without thinking:

- dragging and resizing remain smooth at every edge and corner;
- minimizing, maximizing, restoring, snapping, and closing behave predictably;
- the window has correct layering, shadow, outline, and focus behavior in every state;
- moving between displays with different scaling preserves the intended apparent size;
- typing, clicking, and scrolling continue to work while the window is changing size;
- accessibility tools, keyboard navigation, and window-management utilities can inspect the real controls and the real window.

When an application reimplements these behaviors, it is not merely adding styling. It is becoming a window manager for one window. It must now match years of accumulated platform behavior in every combination of states. The first release may cover the happy path. The exceptional states accumulate.

### Warning signs

The following signals are not proof of a bad design by themselves, but a cluster of them is strong evidence that the foundation deserves scrutiny.

| Signal | What it usually means |
|---|---|
| Ordinary drag, resize, snap, or monitor movement works everywhere except here | The application is competing with the platform's window lifecycle |
| A screenshot looks correct but the live window flickers, leaves holes, or shows stale regions | The visual model depends on timing, snapshots, or multiple partially synchronized surfaces |
| Fixing a display-scale issue requires remembering how the previous size was calculated | Scaling is being stored as mutable history instead of derived from the current display |
| A simple click misses after a resize until the window repaints | Interaction geometry and painted geometry are different sources of truth |
| A taller window produces a larger empty area under the content | Natural content height has been mistaken for allocated layout height |
| Making text shorter fixes one width but creates a new failure at another width | Layout is being tuned to estimates instead of measured to the renderer's rules |
| Every new visual exception adds another special case to hit testing | The visual layer has been allowed to define interaction ad hoc |
| One application needs unusually many screenshots to explain a basic window state | The behavior is not flowing from a simple, inspectable model |
| The newest change makes the previous workaround necessary again | The stack is self-interfering; the next layer will not fix the lower one |

The emotional clue matters too: if a routine platform behavior has become intimidating to touch, the problem is probably structural. Adding another patch increases the number of interactions that must be reasoned about. The way out is usually subtraction.

---

## 2. Own the content, delegate the window

The most consequential lesson is boundary placement.

A desktop window has two kinds of surface. The **shell** is the part the operating system uses to present a window as a first-class citizen: frame, title area, window commands, movement, resizing, layering, shadow, and display-transition negotiation. The **content** is what the application uniquely exists to show and do.

The shell is largely commodity behavior. It is difficult to imitate because much of its value is in edge cases. The content is where design can be distinctive. The sensible default is therefore:

> Let the platform own the shell. Own the content completely.

This does not require accepting a generic-looking product. A content area can have expressive typography, deliberate colour, custom illustration, rich data presentation, and a strong visual identity inside a standard window. A consistent native frame does not erase the brand; it provides a stable, trustworthy stage for it. Conversely, a fully custom frame does not guarantee a better experience, because the frame is present only intermittently. Users notice window behavior when it fails.

### Why imitation attracts teams

Custom shells are attractive for understandable reasons:

- **Pixel control.** Designers can specify an exact silhouette without negotiating platform differences.
- **Visual continuity.** The frame can share the content's palette, lighting, or material language.
- **Perceived simplicity.** Drawing the entire window on one canvas feels cleaner than coordinating custom content with system chrome.
- **Prototype gravity.** A web-like mockup has no native frame. Reproducing the mockup literally can make the frame look like part of the design problem.
- **Local reasoning.** Adding one more custom element seems easier than learning whether the platform already exposes the desired behavior.

Each benefit is real in isolation. The error is treating the frame as a picture rather than as an interactive, stateful, cross-display system.

### The mechanisms that usually go wrong

Several anti-patterns recur when applications imitate a window shell.

**Faking transparency with snapshots.** Capturing what is behind the window and blurring that capture can look convincing in a single screenshot. The background is not static, however. Other windows move, the wallpaper changes, and the application itself is resized. A snapshot is a historical image, not a live material. Visible holes and stale regions are predictable.

**Separating the window from its own outline.** If a layered, transparent, or shadow-bearing accessory surface is drawn by a different mechanism from the main surface, their positions and sizes can diverge during motion. Even when they agree at rest, they may update on different frames. Users perceive this as trailing edges, doubled borders, flicker, or click-through areas.

**Clipping a rectangular surface into a decorative shape.** A rounded or irregular window region is not equivalent to a natively rounded window. Shadows, anti-aliasing, hit testing, focus behavior, and the operating system's assumptions about visible bounds can disagree with the clip. The result tends to be most visible at corners and during animation.

**Intercepting the operating system's non-client contract.** Once a window declines system handling for its frame, it must reproduce not only painting but hit testing, cursor feedback, move and resize loops, snap gestures, menu behavior, and directional layout changes. Reproducing the appearance is a fraction of the work.

**Redrawing the world on every incremental event.** A move or resize generates many notifications. Painting the whole surface synchronously after each one multiplies work and can expose intermediate states. Native window managers typically move or swap a stable surface and repaint on a coalesced schedule. A custom foundation that partially repaints immediately, then fully repaints later, invites visible seams.

**Inventing a display-calculation policy.** A fixed base size multiplied by a scaling factor looks like a display policy. It is not. It ignores display-specific work areas, frame metrics, user preferences, and the platform's suggested geometry during a transition. When the policy is also fed by the window's previous size, tiny rounding differences can accumulate into a ratchet.

### The better boundary

The platform should remain authoritative for shell state. The application should provide content at the logical size it is given and respond to the platform's window notices.

This division gives the application a smaller, more testable problem:

- the outer geometry is an input, not something the application invents;
- the usable content area is the window's client region after native chrome;
- display scaling changes the effective pixel density, not the content's identity;
- painting can be asynchronous and idempotent because it expresses current state rather than driving state transitions;
- custom interaction begins inside the content boundary and is expressed in content coordinates.

If a brand requirement truly cannot be met without custom chrome, treat that as a platform-level project with explicit ownership, invariants, accessibility costs, and lifecycle testing across displays. Do not treat it as a decoration added at the end of a content layout.

---

## 3. Separate need, supply, and allocation

The second great source of layout bugs is a conceptual one: confusing how much space content needs with how much space the window provides.

For every region, three quantities should be explicit.

1. **Intrinsic need.** The minimum height or width required for the content to remain complete and usable at the current width.
2. **Available supply.** The viewport actually left after chrome, outer spacing, fixed headers, and persistent controls.
3. **Allocation policy.** A rule that distributes the difference between supply and need, in both directions.

Many implementations silently collapse the first and third quantities. The container is sized to its natural content, a persistent action bar sits directly after that content, and the remaining window area becomes background. At one carefully chosen window size this looks correct. Make the window taller and the action bar floats in the middle with dead space underneath. Make the window shorter and the action bar disappears below the edge.

### Natural height is a measurement, not a layout decision

A natural height is useful. It tells us the smallest comfortable arrangement of the content. It should remain available for measurement, scrolling, and regression tests. But it answers only "how much is enough?" It does not answer "where should the last section end when more is available?"

The visible outer container should generally fill the usable viewport when that is the visual promise. The footer or persistent action boundary should remain attached to the bottom of that container. The interesting question is then where the surplus goes.

### Do not stretch everything

Equal stretching is not neutral. Increasing every gap, row, input, and heading makes a compact interface look inflated and pushes related content apart. Surplus should flow to the region that becomes more useful when it grows.

A useful pattern is:

- **Fixed rhythm above.** Headers, labels, grouped fields, and primary actions keep their carefully designed dimensions.
- **One flexible work region.** A list, editor, preview, or other content-bearing area absorbs positive surplus.
- **Floors and asymmetry.** The flexible region has a minimum, and related companions grow together only when simultaneous growth preserves alignment. Side notes may stay pinned to the bottom of the flexible band rather than stretching their text blocks.
- **Persistent actions at the boundary.** Footer actions stay reachable at the bottom of the usable viewport, with consistent outer spacing.
- **Dynamic feedback consumes slack first.** When validation or status text grows, it should take space from the flexible region before it moves the footer or clips content.

This is much better than either extreme: a floating card surrounded by emptiness, or a screen of controls inflated to fill every pixel.

### Overflow is a different problem from underflow

Positive surplus and negative surplus need different policies.

Underflow is resolved by allocating spare room. Overflow must be resolved by reducing demand, changing presentation, or scrolling. Shortening text is sometimes appropriate, but it is not a structural overflow solution. If fixed chrome and fixed fields alone exceed the viewport, trimming every flexible text block to one line still leaves the persistent actions unreachable.

A robust layout therefore defines both ends of its range:

- at generous heights, intentional allocation of surplus;
- at normal heights, natural fit without scrolling where possible;
- below the comfortable floor, a reachable overflow behavior, normally scrolling to the persistent actions rather than silently clipping them.

### Verify the layout as a family, not a snapshot

A single default-size screenshot cannot distinguish a responsive layout from a coincidentally fitting one. Review at least the following states:

| Dimension | States worth exercising |
|---|---|
| Window height | Default, minimum comfortable height, tall, maximized |
| Window width | Narrow, default, wide, very wide |
| Vertical content | Static form, longest validation message, multi-line status, many rows |
| Interaction | Empty, editing, busy, success, recoverable error |
| Display scale | Common fractional and integer scales on different displays |
| Transition | Grow then shrink, enter a constrained state then leave it |

For every state, the invariants should be stated explicitly: persistent actions remain inside the viewport and clickable; flexible regions do not fall below their floors; feedback does not overlap content; returning to a previous size returns to the previous layout without accumulated offsets.

---

## 4. Display scaling is derived state

Few areas punish mutable truth as quickly as display scaling.

Physical pixels describe the device. Logical or device-independent pixels describe layout intent. A window on a display with a scaling factor maps one to the other. The mapping should be a pure function of the current display context whenever a layout decision is made.

Problems appear when scaling becomes history:

- multiplying the previous width by the new factor;
- storing a scale from startup and assuming it is still true on another display;
- computing outer size from client size without accounting for native frame metrics at the target density;
- treating a platform-suggested size during a transition as if it were a new logical preference;
- applying a second "comfort" multiplier because a large screen looks underfilled.

Each rule may seem locally plausible. Together they make window size path-dependent: the same user action produces different results depending on the route taken to the display. A user experiences this as the window changing its mind, growing after a round trip, overflowing a monitor, or refusing to shrink.

### Invariants that survive a display change

A clean implementation separates three things:

- **Intent.** The default content size, in logical units, at first launch.
- **Current geometry.** The physical outer rectangle the platform currently assigns.
- **Layout input.** The physical client rectangle divided by the current display scale.

When the display changes, the current scale and the platform's suggested physical rectangle are inputs. The application updates fonts and child geometry, but it does not independently invent a new outer size from the previous one. Native non-client metrics belong to the outer frame calculation; they should not be guessed as constants that happen to match one theme or scale.

A round trip across several displays should return to the original logical size within platform rounding. One physical pixel of drift is rounding. A monotonic trend across repetitions is a bug. The correct test is not merely "does it open on each display?" It is "does it remain stable under A → B → C → A and rapid intermediate transitions?"

### Transition quality is an architectural property

Flicker and visible intermediate layouts are not only animation polish. They reveal which layer owns geometry and when work happens during a transition.

An application that immediately repaints heavy content for every incremental size event is competing with the compositor's own smoothness. Prefer to update the model and child placement, request a repaint, and let the platform coalesce it. Synchronous repaint should be reserved for the few moments where atomic visual replacement is genuinely required. Likewise, hit-test geometry should be derived from current state at event time, not from the most recent paint. Painting may lag behind a resize; user input cannot.

---

## 5. Compact design is an allocation philosophy

Compact interfaces are often misunderstood as interfaces with less of everything. That path produces a dense wall of compressed controls, shortened labels that have lost their meaning, and layouts that only work at one size.

Real compactness is disciplined allocation. It spends less space on repetition and chrome so that more space remains for the information and actions people came to use.

### Density is not deletion

Removing duplication is valuable. Several labels may repeat one promise. A heading may restate the button below it. A caption may explain what the control already makes obvious. Removing such text reduces reading load and returns vertical space.

But not all repeated meaning is noise. Constraints, consequences, recoverability, privacy scope, and destructive intent must remain somewhere. The test is not "how many words can be removed?" It is "can a first-time user still predict what will happen and recover from a mistake?"

The same distinction applies to controls. Smaller control chrome can improve scanability. Hit areas below comfortable interaction sizes do not. Removing a persistent explanation may be appropriate; removing the only indication that an action is irreversible is not.

### Shrink the structure before shrinking the type

When space is tight, the order of concessions matters:

1. Remove or merge duplicated copy.
2. Reduce ornamental padding and redundant separators.
3. Reduce decorative icon containers or chrome around controls.
4. Tighten row pitch and gaps within a consistent scale.
5. Only then consider reducing typographic hierarchy or primary control size, and stop at readable, operable floors.

Reversing that order produces an interface that technically fits but feels hostile: tiny text, cramped labels, uncertain hit targets, all surrounded by generous empty decoration.

### Measure with the renderer that will draw

Text-width estimates are useful for fast geometry and for reserving space. They are not measurements. Real fonts differ by script, weight, kerning, fallback, hinting, and the renderer itself. Long unbroken tokens behave differently from prose. Mixed-language content can exceed an optimistic model by a full line.

The practical rule is to design with estimates, then gate with measurements:

- measure the actual font stack and renderer used by the product;
- include every language the product claims to support;
- include the longest real validation, status, and error messages, not only the default idle copy;
- leave deliberate slack for wrapping dynamic content;
- keep a bounded fallback for pathological input, but distinguish that safety net from normal presentation;
- assert that normal states never trigger the emergency truncation.

If a measured line breaks the model, fix the model or the copy, then re-run all sizes. Do not tune one screenshot.

### Design margins for real content, not ideal content

A row that fits a short title will eventually receive a long one. An adornment placed at the top right of a text region can overlap the first line once the label above it is removed. Every floating badge, action, or indicator needs a reserved exclusion zone. Adjacent content should wrap or truncate at that boundary, not paint underneath it.

This is especially easy to miss after simplification. Removing a visual element can enlarge the space available to another and accidentally move it into collision. Every simplification should include a new collision review.

### Feedback is part of the density budget

Success, failure, validation, busy, and recovery states are not rare overlays that can be ignored until the end. They change the height of footers, side panels, and action areas. If only the calm state is designed, feedback will break the layout exactly when clarity matters most.

There are two good patterns:

- Put transient confirmation on the affordance that caused it when the affordance can express success clearly and the message is unambiguous.
- Reserve bounded, predictable space for information that must be read while acting, and let it consume flexible slack before moving persistent actions.

Avoid stacking a second confirmation beside an already clear inline success state. Repetition in calm layout is clutter; repetition during feedback is also a consistency problem.

### Do not hide structural overflow with ellipses

Truncation is appropriate for an unexpectedly long value in a bounded slot. It is not appropriate as a general strategy for a viewport that is simply too short for its fixed controls. If the minimum useful form cannot fit, give the user a way to reach the rest. A scroll path that covers wheel, keyboard, focus visibility, and moving embedded native controls is honest. Silent truncation that keeps only a reassuring screenshot is not.

---

## 6. One geometry, two consumers

Custom-painted interfaces are common and often beautiful. Problems arise when painting, layout, hit testing, scrolling, and native child controls each maintain their own idea of where things are.

A healthier architecture treats geometry as data with one authority:

- layout computes rectangles and constraints from state;
- painters draw those rectangles;
- hit testing tests the same rectangles;
- native child controls are positioned and clipped from the same rectangles;
- overlays such as menus, popups, banners, and dialogs are derived from the current viewport when needed.

Paint should be a consumer of layout, not the place where interaction state becomes true. If a button can be clicked only after a repaint has stored its position, input that arrives before the repaint will miss. Resizing, display changes, scrolling, and animation all widen that race.

### Nested surfaces need coordinated motion and clipping

When an opaque native control sits above a painted surface, the two are separate windows even if they look like one composition. They must move together when the page scrolls, and the embedded control must be clipped at the same boundaries as its painted backing. Otherwise the backing slides away while the control remains, or a field floats over a fixed toolbar.

Scrolling a mixed surface has a second rule: pointer messages over a native control may be consumed by that control for its own internal scrolling. The container cannot assume it sees every wheel event. Keyboard scrolling and carefully chosen sentinel regions help, but the deepest fix is to avoid an architecture that hides essential reachability behind one input route.

### Caches are promises

A cached rectangle is a promise that the state it was derived from has not changed. The more independently a cache lives from that state, the more likely it becomes a stale hit target. Prefer pure derivation for small, cheap geometry such as an overlay over the current client area. Where caching is necessary for performance, invalidate it from the same state transition that changes the input, not from a later rendering side effect.

---

## 7. Constraints must include the environment

A minimum window size is a statement about the application's content, but the environment imposes its own limits. The screen work area may be smaller than the application's preferred minimum, especially after accounting for system chrome at a high display scale. If the application insists on a minimum larger than the available workspace, the window manager must either violate one of the constraints or place part of the window out of reach.

The robust rule is: preferred minimum ≤ usable work area. When the environment cannot honor the preferred floor, switch to the designed constrained mode rather than pretending the floor still applies.

A constrained mode should answer four questions:

- What is clipped by the viewport rather than resized to zero?
- What input methods can reveal the hidden region?
- Do embedded controls and focus move with that region?
- Does leaving the constrained state restore the normal layout exactly?

These are fallback requirements, not permission to design for a tiny screen by making everything tiny.

---

## 8. Verification must include the system, not only the drawing

Automated layout tests are valuable. They are also easy to overtrust when they use the same simplified model that caused the bug. A fit test based on estimated glyph widths can pass for months while the real renderer wraps an extra line. A hit test can pass while the real window manager has not yet delivered a resize message. A screenshot generated by asking a window to render itself offscreen may not expose live compositor defects.

Use layers of evidence.

### Layer 1: pure invariants

Geometry, allocation, ordering, clamping, and state transitions should be deterministic functions where possible. Test them directly: footer stays at the bottom; spare height goes only to the flexible region; floors hold; long text consumes slack; scrolling clamps; resetting a constraint restores zero offset. These tests are fast and explain failures precisely.

### Layer 2: renderer-backed measurement

Measure text with the real font and drawing stack. Render real states offscreen, including multiple locales and worst credible dynamic messages. Check not only for panic and clipping but also for semantic survival: important feedback must not be elided, action labels must remain complete, and default states must never reach the emergency fallback.

### Layer 3: real window lifecycle

Exercise an actual window, not only rectangles. The platform is part of the interface. Useful observations include outer and client bounds, display scale, logical size, responsiveness during repeated transitions, stable final geometry, native maximize and restore, minimize and recovery, and whether the final window returns to its original size after a display round trip.

For cross-display behavior, record both physical and logical sizes. Expect harmless rounding. Distinguish rounding from a trend. Test several transitions and a burst of rapid ones, because defects that accumulate are often invisible after one move.

### Layer 4: human-visible states

Finally, look at real captures from real builds. Cover both languages offered, both calm and demanding content states, generous and tight windows, and the main interactive overlays. Visual inspection is especially important when a defect is about flicker, transparency, clipping, or alignment that geometry alone does not model. Automated counts cannot certify calmness.

### Include the adversarial state

The most revealing states are usually transitions, not resting pages:

- shrink until something must give, then ask how a user reaches it;
- grow tall enough that surplus must go somewhere;
- trigger the longest feedback while the window is at its smallest supported size;
- resize while a modal, menu, or transient message is open;
- move across displays with different scaling and return;
- scroll a mixed custom-and-native surface until its persistent actions come into view.

If those states are not part of the design, they will be designed accidentally by the bug reports.

---

## 9. The recovery playbook

When the warning signs accumulate, resist the urge to add one more layer of polish. Recover in a deliberate order.

### Step 1: name the layer of each problem

Separate symptoms into four buckets:

1. **Shell and platform contract:** window frame, compositing, drag, resize, display transitions.
2. **Layout model:** allocation of surplus, overflow, anchoring, scrolling.
3. **Content and measurement:** wrapping, truncation, collision, dynamic feedback.
4. **Surface interaction:** hit testing, focus, native child controls, overlays.

A display flicker is not a layout bug. Empty space beneath a footer is not a colour problem. A stale click target is not a reason to redesign a button. Naming the layer prevents expensive fixes in the wrong place.

### Step 2: subtract non-platform ownership

Remove mechanisms that duplicate the platform before tuning anything that sits on top of them. This often means deleting more code than adding it. Deleting a second invisible window, a synthetic shape, a snapshot background, or a manual transition policy is not lost work; it is the removal of future interactions.

Make the smallest standard window that can host the content. Restore native shell behavior. If a custom visual effect cannot survive that simplification, its replacement is a design question, not a reason to restore the fragile stack.

### Step 3: separate measurement from allocation

Keep the geometry that measures natural need. Add an explicit visible container and an explicit rule for surplus. Protect fixed rhythm. Choose the flexible region that deserves growth. Anchor persistent actions. Then test the whole size family.

### Step 4: restore a single source of interaction truth

Make hit targets derive from current state or from invalidations triggered by the state change itself. Recompute overlays from the live viewport. Move and clip embedded controls with their painted geometry. Add a debug or test invariant when two representations must coexist.

### Step 5: verify with independent eyes

Builders become accustomed to the path their work took. A read-only review that asks "what happens on a small screen, during a resize, before repaint, after returning to the first display?" surfaces assumptions the original model treats as fixed. Give reviewers the code and the invariants, not only a summary of the intended behavior. Then rebuild and test the actual artifact users run.

---

## 10. A compact review checklist

Before shipping a desktop interface, ask:

**Foundation**

- Does the platform own window frame, movement, resizing, layering, shadow, and snapping?
- Is the content surface sufficient, without hidden companion windows or synthetic transparency?
- Is there exactly one live surface for a given region?
- Does painting express state without being responsible for making that state true?

**Display and lifecycle**

- Is scale derived only from the current display context?
- Are outer bounds computed with the real native chrome for that display?
- Does a multi-display round trip restore the original logical size within rounding?
- Do rapid moves remain responsive and settle to one stable frame?
- Are hit targets correct even before the next repaint?

**Layout**

- Are intrinsic need, available supply, and allocation policy named separately?
- Do persistent actions stay at the usable bottom edge at every supported height?
- Does surplus go to a region whose growth helps the user?
- Do flexible regions have floors?
- Does expanding feedback consume slack before moving actions or clipping text?
- Can a constrained viewport reach every essential action by more than one input method?
- Do embedded native controls move and clip with their painted backing?

**Typography and density**

- Did real rendering measure the actual fonts, scripts, and longest normal messages?
- Do normal states avoid emergency truncation?
- Is every safety, consequence, and recovery message still present after copy editing?
- Do long titles wrap before floating adornments?
- Are interactive targets still comfortably operable?
- Is confirmation shown once, on the most relevant affordance?

**Evidence**

- Were pure geometry invariants tested?
- Were real rendered states inspected?
- Were real window transitions measured?
- Were actual final artifacts exercised, in both generous and constrained conditions?

---

## 11. Conclusion

A calm desktop interface is rarely the result of one brilliant layer. It is the result of each layer doing its own job and declining the others'.

The platform is better at being a window than an application will be. Content layout is better modeled as explicit allocation than as a pile of natural sizes. Display scaling is safer as a derived fact than as remembered state. Interaction geometry should be the same truth that painting consumes. Compactness is achieved by removing noise and spending space deliberately, not by compressing everything until it fits a single screenshot.

The hardest step is admitting that some of the most elaborate code is solving a problem the application should never have owned. Once that is seen, the return path is straightforward: restore the standard foundation, retain the distinctive content, separate the layout quantities, measure what the renderer actually does, and test in the states where real users live. More often than not, the improved result is smaller, more stable, and quieter than the workaround it replaces.