"""Points the overhead circuit breakers' click spots at the systems, in an installed aircraft.

cb_click_spots.py <aircraft dir> [--dry-run]

X-Plane click-tests exactly one interior object, the `*_click.obj` one, and all
52 breaker caps do have a spot in it -- but the manipulator on 42 of them came
from the cockpit behaviour XML and writes `fbw/cockpit/CB_<NAME>`, the clip that
moves the cap and nothing else. Only the ten FlyByWire reset buttons (FMC A/B/C,
FWS 1/2, AESU 1/2, ARPT NAV, NSS AVNCS, NSS FLT OPS) carried a manipulator the
systems read, which is why those were the only ones that did anything.

The converter writes the right manipulator (`msfs2xp-aircraft/src/main.rs`
`circuit_breakers`) but used to leave an XML one in place where it found it;
this is the installed-aircraft twin of that fix. `CIRCUIT BREAKER CLOSED:<n>` is
what `breakers.rs` reads, and it keeps `L:A32NX_RESET_PANEL_<name>` in step with
it both ways, so a breaker still halts FlyByWire's own software.

Records itself in objects/optimize_state.json and runs once.
"""
import json
import os
import re
import sys

STATE_KEY = 'cb_click_spots'
PANEL_ONLY_BASE = 10000
NODE = re.compile(r'^ANIM_trans_begin fbw/cockpit/(CB_\S+)$')
MANIP = re.compile(r'^ATTR_manip_toggle \S+ \S+ \S+ (\S+) ')

# Keep in step with `src/circuits.rs` and `msfs2xp-aircraft/src/main.rs`: the
# synthetic circuit number is the index in this list, so the order is the data.
PANEL_CB_NODES = [
    'CB_AESU1', 'CB_AESU2', 'CB_AICU1', 'CB_AICU2', 'CB_ARPT_NAV', 'CB_ATC', 'CB_AVS1', 'CB_AVS2', 'CB_BSCS1',
    'CB_BSCS2', 'CB_CIDS1', 'CB_CIDS2', 'CB_CIDS3', 'CB_CPCS1', 'CB_CPCS2', 'CB_DSMS', 'CB_DTLNKROUTER',
    'CB_ENG1_EIPM2', 'CB_ENG2_EIPM1', 'CB_ENG3_EIPM2', 'CB_ENG4_EIPM1', 'CB_ESS_TR', 'CB_FLAPS1', 'CB_FLAPS2',
    'CB_FMC_A', 'CB_FMC_B', 'CB_FMC_C', 'CB_FQMS1', 'CB_FQMS2', 'CB_FWS1', 'CB_FWS2', 'CB_GCU', 'CB_LGCIS1',
    'CB_LGCIS2', 'CB_NSS_AVNCS', 'CB_NSS_FLT_OPS', 'CB_PACK1_CTL', 'CB_PACK2_CTL', 'CB_PAX_BBAND', 'CB_SCS1',
    'CB_SCS2', 'CB_SDF1', 'CB_SDF2', 'CB_SDF3', 'CB_SLAT2', 'CB_SLATS1', 'CB_TCS1', 'CB_TCS2', 'CB_TR1',
    'CB_TR_2A', 'CB_VCS1', 'CB_VCS2',
]


def manip_for(node):
    number = PANEL_ONLY_BASE + PANEL_CB_NODES.index(node)
    label = node[len('CB_'):].replace('_', ' ')
    return f'ATTR_manip_toggle hand 1 0 fbw/CIRCUIT_BREAKER_CLOSED_{number} {label} circuit breaker'


def rewrite(lines):
    """Every CB spot's manipulator, pointed at the breaker instead of the clip."""
    out, node, changed = [], None, []
    for l in lines:
        m = NODE.match(l)
        if m:
            node = m.group(1) if m.group(1) in PANEL_CB_NODES else None
        elif l == 'ANIM_begin':
            node = None
        elif node and MANIP.match(l):
            want = manip_for(node)
            if l != want:
                changed.append((node, MANIP.match(l).group(1)))
                l = want
            node = None
        out.append(l)
    return out, changed


def main(argv):
    if not argv or argv[0] in ('-h', '--help'):
        print(__doc__)
        return 0
    aircraft, dry = argv[0], '--dry-run' in argv
    objects = os.path.join(aircraft, 'objects')
    if not os.path.isdir(objects):
        print(f'no objects/ in {aircraft}')
        return 1
    state_path = os.path.join(objects, 'optimize_state.json')
    state = {}
    if os.path.isfile(state_path):
        with open(state_path, encoding='utf-8') as f:
            state = json.load(f)
    if state.get(STATE_KEY):
        print('cb_click_spots: already applied')
        return 0

    name = next((n for n in sorted(os.listdir(objects)) if n.endswith('_click.obj')), None)
    if not name:
        print('no *_click.obj')
        return 1
    path = os.path.join(objects, name)
    with open(path, encoding='utf-8', errors='replace') as f:
        lines = f.read().split('\n')
    out, changed = rewrite(lines)
    done = sum(1 for l in out if 'circuit breaker' in l)
    print(f'{name}: {len(changed)} manipulators rewritten, {done} of {len(PANEL_CB_NODES)} breakers now reach the systems')
    for node, was in changed:
        print(f'  {node}: was {was}')
    if done != len(PANEL_CB_NODES):
        missing = [n for n in PANEL_CB_NODES if f'fbw/CIRCUIT_BREAKER_CLOSED_{PANEL_ONLY_BASE + PANEL_CB_NODES.index(n)} ' not in '\n'.join(out)]
        print(f'  no click spot for: {", ".join(missing)}')
    if dry or not changed:
        return 0
    with open(path, 'w', encoding='utf-8', newline='\n') as f:
        f.write('\n'.join(out))
    state[STATE_KEY] = True
    with open(state_path, 'w', encoding='utf-8') as f:
        json.dump(state, f, indent=1, sort_keys=True)
    print(f'{name}: written')
    return 0


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
