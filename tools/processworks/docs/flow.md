# Flow between equipment

For studies and learning, at your own risk. Nothing here is a certified size for a valve, a relief device or a pipe.

## Valves

A steady `valve` takes `outlet-pressure`, `pressure-drop` or a size: `kv`, the m³/h of water it passes at 1 bar. With a
size it finds the pressure behind it, or says that it chokes and what size would do. It always reports the `kv` it
needs, whether it is `choked` and the `choking_pressure_pa`. Valves over time (`valves` in a simulation) use the same
equations. `xt` (0.7) and `fl` (0.9) are the valve's factors for choking gas and liquid.

- Gas and liquid that doesn't boil follow IEC 60534-2-1.
- Liquid that boils inside, and gas and liquid together, follow the omega method with delayed boiling of Diener and
  Schmidt, the basis of ISO 4126-10. It needs two more equilibria for each liquid.

| Checked against | Result |
| --- | --- |
| `fluids` 1.3.1, IEC sizes for water and steam, choked and not | 0.3 % |
| Exact isentropic flow of water and steam in equilibrium, CoolProp, 10 to 100 bar, 12 states | within 3 % |
| 20 measured flows of steam and water (1 to 10 % steam, 5 to 17.5 bar) through a 10 mm safety valve, La Sapienza | 10 % low on average, 12.5 % rms, from 19 % low (5 bar) to 3 % high (15 bar) |
| The IEC formula for boiling liquid | within 6 % when more than 20 K below boiling; 14 % less at 8 K below, 29 % more right at the boiling point |

## Relief devices and fires, over time

```json
"reliefs": [{"name": "psv", "from": "drum", "to": "flare", "set": "15 bar", "capacity": "20 t/h"}],
"fires": [{"name": "fire", "vessel": "drum"}]
```

`lift` is `pop` (open at `set`, closed again `blowdown`, 7 %, below it), `proportional` (fully open at the
`overpressure`, 10 %) or `disc` (bursts and stays open). The size is an `area` or a `capacity`: kg/s of air at 15 °C at
the set pressure and overpressure. Pressures are absolute. Setting `psv.opening` to 0 in the schedule holds a
proportional one shut; one that pops opens again the next time its pressure is passed. `psv.flow` and `psv.mass_flow`
are written down.

A fire heats the wet part of a vessel by the formula known from API 521 (taken from works that quote it, not from the
standard itself), `43.2 kW · factor · A^0.82` (70.9 with
`"drainage": "poor"`). `A` follows the level. Set `fire.factor` from 0 to 1 in the schedule to start it.

Not covered: the wall above the liquid getting hot, liquid swelling up into the valve, back pressure that builds up in
the pipe behind it, chatter.

## Pumps and compressors, over time

A `pump` moves a set `flow` or follows a `curve`: `{"head": "60 m", "flow": 50, "speed": 1}`, the head against which
nothing flows and the m³/h against none. The same works for a gas, with the isentropic head. No surge.

## Pipes

- **Gas and liquid:** Beggs and Brill, which agrees with `fluids` to 1e-13. Going down a slope steeper than 5 to 15 degrees
  a falling film of liquid is worked out too, and counts where it leaves the lower pressure.
- **Fast gas:** the enthalpy includes the kinetic energy, so the pipe chokes at the speed of sound, which is an error
  that says where.
- `outside_the_data` in the report says when two phases flow in a pipe wider than 0.3 m, or fill or may fill one that
  goes steeply down.

Air and water against measurements. "Off" is calculated less measured, in Pa/m; a pipe full of water weighs 9 770.

| Measured | Runs | Off on average | Off, rms |
| --- | --- | --- | --- |
| Up a vertical 38 mm tube (Lehigh, 1968) | 169 | -380 | 620, 14 % of the reading |
| Down the same tube, a falling film | 113 | 20 | 420 |
| Down, where water faster than 0.86 m/s may fill the tube (reported as outside the data) | 14 | 2 560 | 2 900 |
| Down, everything else | 42 | -710 | 1 650, up to 7 050 |
| Level, 19 mm (Leeds, 2023) | 64 | 220 | 50 % of the reading |
| Up at 15 degrees, 19 mm (Leeds) | 47 | 150 | 12 % of the reading |
| Level, 102 mm (Dhahran, 2015) | 60 | 240 | 1.75 times too high on average |

The share of liquid in the Leeds pipe is right to 22 % (level) and 12 % (15 degrees). So count on 15 % where the weight
of the liquid rules, on a factor of up to 2 for friction in a level pipe, and on little where liquid falls fast. The
Lehigh readings were read by eye from a scan, the film was chosen with 36 of them in view, and where the tube fills with
all. On 73 at water rates that were not among the 36 the film is as good. Down a slope between level and vertical
nothing measured was found, nor for other fluids than air and water.

| Also checked against | Result |
| --- | --- |
| Steam and water choking in a 16 mm nozzle with a 0.68 m throat, 21 to 87 bar, 8 runs (Karlsruhe) | 4 % low on average, from 12 % low to 17 % high |
| Fanno's closed form for a gas in an insulated pipe, to Mach 0.9 | 0.3 % |
| The closed form for a gas line at one temperature | 0.2 % |
| Water, steam, nitrogen and methane with friction, slope and heat, own integration with CoolProp, 18 cases | 0.12 % of the pressure |
