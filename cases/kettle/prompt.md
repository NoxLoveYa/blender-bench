Model the old electric kettle in the reference pictures, as a realistic game prop. It is a bell-shaped metal
kettle on a round metal base, with a long S-shaped spout, a domed lid with a wooden knob, a turned wooden grip on two
metal straps, a round thermometer on the front and three brass plug pins on one side of the base.

What matters most, in this order: 1. silhouette and proportions, 2. how the parts join, 3. materials, 4. small details.

Limits: at most 15 000 triangles in total; textures at most 2048 x 2048; every material and texture must be exported in
the GLB, not only kept in the .blend. Curved outlines (base, body, lid, spout, straps, grip) must look smooth, without
visible facets or shading seams. No floating parts and no unintended gaps or holes: every part touches or enters its
neighbour.

## The pictures

All are orthographic renders on grey. The six full views share one scale: each picture is 0.484 m wide and high, and its
middle is the middle of the kettle's bounding box. Four close-ups show small parts:

- refs/close-dial.png: the thermometer, straight from the front.
- refs/close-handle.png: the grip, the straps, their wall plates and the lid knob (yaw 55, pitch 15).
- refs/close-plugs.png: the three plug pins (yaw 55, pitch 25).
- refs/close-spout.png: the mouth of the spout (yaw 330, pitch 30).

## Directions and overall size

The thermometer is on the front. Left and right below are the kettle's own: its left is +X (the plug pins, on the right
side of the front view), its right is -X (the spout, on the left side of the front view). The round base and body are
centred on the Z axis. All sizes are in metres; z is the height above the floor.

- Height 0.305 (top of the grip).
- Width along X 0.321: from the tip of the spout at x = -0.165 to the ends of the plug pins at x = +0.156.
- Depth along Y 0.249 (the base, the widest round part).

## Base and body

Base and body are round (surfaces of revolution), from the floor up:

| z | part | diameter |
|---|---|---|
| 0.000 to 0.042 | base: a plain upright drum with a flat closed underside and barely rounded edges | 0.248 |
| 0.042 to 0.046 | narrow recessed groove | 0.232 |
| 0.046 to 0.072 | fat rounded ring, a convex bulge, widest at z = 0.055 | up to 0.240 |
| 0.072 to 0.078 | small flat step | 0.208 |
| 0.078 to 0.112 | concave sweep inwards and up | 0.208 to 0.175 |
| 0.112 to 0.161 | nearly straight wall, leaning in slightly | 0.175 to 0.160 |
| 0.161 to 0.193 | rounded shoulder | 0.160 to 0.100 |
| 0.193 to 0.198 | short neck under the lid | 0.100 to 0.106 |

## Lid and knob

- The lid sits closed on the neck. Its edge is a thin rolled rim, diameter 0.108, at z = 0.198 to 0.200.
- Above the rim it rises as a low dome: diameter 0.088 at z = 0.205, 0.058 at z = 0.218, 0.040 at z = 0.224, and closes
  under the knob at z = 0.226.
- The knob is turned dark wood standing in the middle of the dome: a foot disc (diameter 0.020, z = 0.226 to 0.230), a
  narrow waist (0.015, to z = 0.238), a rounded head (0.024, to z = 0.248), and on top of the head a small domed metal
  button (0.011) that ends at z = 0.252.

## Spout

On the right side (-X), one smooth round tube that runs into the body without a gap.

- It grows out of the lower body between z = 0.072 and 0.112, with a root about 0.038 wide from front to back.
- It runs out and bends up in a round elbow. The underside of the elbow goes from (x = -0.105, z = 0.072) to
  (x = -0.134, z = 0.100); the inside of the bend is near (x = -0.113, z = 0.117).
- It then rises almost straight, centred near x = -0.125, thinning from 0.020 across at z = 0.12 to 0.015 at z = 0.17.
- At the top it bends outwards and opens into a flared beak-like mouth about 0.020 wide: the lower lip reaches out to a
  point at x = -0.165, z = 0.189, and the back of the mouth flicks up into a small upright tongue that ends at
  x = -0.145, z = 0.211. The mouth is open and dished, not a capped end.
- A thin dark seam line runs down the outer face of the spout.

## Handle

A bail handle in the X-Z plane, over the lid: a wooden grip, two metal straps, two wall plates. Both sides are mirror
images of each other.

**Grip.** Turned dark wood, horizontal along X, 0.120 long (x = -0.060 to +0.060), its axis at z = 0.290. From the middle
outwards: a double-ringed central collar (diameter 0.029, about 0.010 wide), a neck (0.016), a long swelling bulb
(0.027, fattest 0.022 from the middle), a slim neck (0.012, 0.043 from the middle) and an end disc (0.024). The two
halves are alike.

**Straps.** Flat metal strips about 0.0025 thick, their broad face seen from the left and right.

- Each starts in a round eye at z = 0.191, x = 0.073 out from the middle, pinned to its wall plate by a domed rivet
  (diameter 0.012).
- Above the eye it pinches to 0.005 wide (front to back) at z = 0.206, then swells into a long leaf shape, 0.024 wide
  around z = 0.24, and narrows again below the grip.
- Seen from the front it bows outwards, to x = 0.080 at z = 0.235, then curves in to x = 0.061 at z = 0.277.
- It ends in a round eye lying flat on the outer face of the grip's end disc, fixed by a domed rivet (diameter 0.012) on
  the grip's axis.

**Wall plates.** A flat ornamental plate about 0.029 wide on each side of the body, from z = 0.149 to 0.200: a round ear
at the top for the strap's pivot (diameter 0.018), a narrow waist at z = 0.179, two rounded side lobes (the widest
part, at z = 0.170) and a point at the bottom. Three small domed rivets (diameter 0.005): one in each lobe and one below
them in the middle. The plate stands upright: its lower part lies on the body wall, and its ear rises clear of the
shoulder, which curves away inwards. The one on the right side sits behind the spout.

## Thermometer

On the front (-Y), centred at x = 0, z = 0.132, set into the body wall and leaning back with it.

- A round metal bezel, diameter 0.056, standing about 0.010 proud of the wall, with a clear glass face about 0.048
  across.
- Around the bezel, where it meets the wall: a thin crusted grey seal and a ragged reddish-brown rust halo.
- The dial is cream off-white, stained, with black print. "THERMOMETER" runs in a slight arch above the centre; "°F"
  with "°C" under it stand below the centre. A circular track of fine tick marks, with longer ones at regular steps, goes
  all the way round.
- Outside the track, Celsius: 25 at the left (9 o'clock), 50 at the top, 75 at the right, 100 at the bottom. Inside the
  track, Fahrenheit, at the same four places: 77, 122, 167, 212.
- The needle is dark blue-green: a long thin pointer to the left and a little up (about 15 degrees above 9 o'clock), a
  short tail with an arrow-shaped end opposite, and a round hub with a small grey pin.

## Plug pins

Three identical brass pins on the left side (+X) of the base, pointing straight out from the drum, level, their centres
at z = 0.021. One points along +X; the other two are turned 19 degrees from it, one to the front and one to the back.

Each one, from the wall outwards: a thin brass washer (diameter 0.034), a glossy black insulating ring inside it, a
stepped brass disc (about 0.025), and a round pin (diameter 0.010) that ends 0.156 from the Z axis, with a thin
horizontal slot across its end.

## Materials and wear

Colours are approximate sRGB base colours.

- **Base, body, lid, rivets:** old nickel-plated metal, a warm grey-silver (#9E8F80), metallic about 0.8, roughness
  mostly 0.35 to 0.6 with duller patches. Uneven and mottled: cloudy brownish tarnish, small pits, dents and scratches,
  dirt in the grooves and along the edges.
- **Bottom of the base:** ragged dark brown-black patches where the plating is worn and grimy, along the lowest
  centimetre all the way round.
- **Spout:** the same metal, a bit darker (#766B61) and duller (roughness about 0.65).
- **Straps and wall plates:** tarnished metal with a greenish-olive grey cast (#867D6B), metallic about 0.7, roughness
  about 0.55, darkened worn edges.
- **Grip and knob:** very dark reddish-brown varnished wood (#321C15, the knob nearly black), not metallic, roughness
  about 0.45, with redder worn spots on the grip's high points.
- **Plug brass:** tarnished yellow-brown brass (#937B5F), metallic 0.9, roughness 0.4 to 0.7, with dark grime around the
  washers.
- **Glass:** clear; the print and needle must stay readable through it.
