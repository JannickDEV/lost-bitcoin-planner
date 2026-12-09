"""Build ../data/game_data.json (the single file the Rust planner loads) from ../data/raw/*.json
plus code-derived rules recovered from the game's IL2CPP code.

Usage: python -I build_data.py
Every constant written here that does not come from data/raw names the game method it comes from.
"""
import json
import math
import os

HERE = os.path.dirname(os.path.abspath(__file__))
RAW = os.path.join(HERE, '..', 'data', 'raw')
OUT = os.path.join(HERE, '..', 'data', 'game_data.json')


def load(name):
    with open(os.path.join(RAW, name), encoding='utf-8') as fh:
        return json.load(fh)


def en(v):
    if isinstance(v, dict) and 'en' in v:
        return v['en']
    return v


def round_price(p):
    """UpgradeDef.RoundPrice @0x109E2B0 (Python round() is banker's, like Math.Round)."""
    if p < 1000:
        return float(round(p))
    m = 10.0 ** (math.floor(math.log10(p)) - 2)
    return round(p / m) * m


def f32(x):
    import struct
    return struct.unpack('<f', struct.pack('<f', x))[0]


def finds_per_layer():
    """Share of ordinary heap cells per layer that a crane delivers as Find cargo (HandsOnly but
    not NotForCranes, plus golden cells), the data-carrier part of it, and what cranes set aside.
    Same approximations as crane_scrap_tables.py (uniform hashes)."""
    import importlib.util
    spec = importlib.util.spec_from_file_location('cst', os.path.join(HERE, 'crane_scrap_tables.py'))
    cst = importlib.util.module_from_spec(spec)
    import sys
    argv = sys.argv
    sys.argv = [argv[0], RAW]
    try:
        spec.loader.exec_module(cst)
    finally:
        sys.argv = argv
    layers = []
    for L in range(1, 9):
        probs, _ = cst.cell_probs(L)
        ph = pn = ps = prest = 0.0
        for tid, p in probs.items():
            t = cst.BY_ID[tid]
            h = cst.hands_only(t)
            nf = cst.not_for_cranes(t)
            if h:
                ph += p
            if nf:
                pn += p
            if h and not nf and t['dataCarrier']:
                ps += p
            if h or cst.crane_group(t) == 2:
                prest += p
        golden = cst.PG * (1.0 - ph)
        layers.append({'layer': L, 'p_find': ph - pn + golden, 'p_stick': ps, 'p_golden': golden,
                       'p_aside': pn, 'p_rest': prest - pn + golden})
    return {'per_layer': layers, 'golden_one_in': cst.GOLD_ONE_IN}


def main():
    enums = load('enums.json')
    stat_names = {int(k): v for k, v in enums['StatId'].items()}
    op_names = {int(k): v for k, v in enums['EffectOp'].items()}
    cat_names = {int(k): v for k, v in enums['UpgradeCategory'].items()}
    kind_names = {int(k): v for k, v in enums['BuildingKind'].items()}
    mach_names = {int(k): v for k, v in enums['MachineType'].items()}
    group_names = {int(k): v for k, v in enums['CargoGroup'].items()}
    matcat_names = {int(k): v for k, v in enums['MaterialCategory'].items()}

    balance = load('Balance.json')
    base_stats = {int(s['stat']): float(s['value']) for s in balance['baseStats']}
    stats = [{'id': i, 'name': stat_names.get(i, f'Stat{i}'), 'base': base_stats.get(i, 0.0)}
             for i in sorted(set(stat_names) | set(base_stats))]

    # ---- upgrades (GameDatabase.Load sorts by (category, sortOrder) – <Load>b__224_3)
    ups = load('upgrades.json')
    ups.sort(key=lambda u: (u['category'], u['sortOrder'], u['id']))
    upgrades = []
    for u in ups:
        costs = [float(c) for c in (u.get('costs') or [])]
        level_costs = []
        for lv in range(int(u['maxLevel'])):
            raw = costs[min(max(lv, 0), len(costs) - 1)] if costs else \
                u['baseCost'] * math.pow(f32(u['costGrowth']), lv)
            level_costs.append(round_price(raw))
        upgrades.append({
            'id': u['id'],
            'name': en(u['displayName']),
            'description': en(u['description']),
            'category': cat_names[u['category']],
            'sort_order': u['sortOrder'],
            'max_level': u['maxLevel'],
            'base_cost': float(u['baseCost']),
            'cost_growth': float(u['costGrowth']),
            'costs': costs,
            'level_costs_at_100pct': level_costs,
            'effects': [{
                'stat': e['stat'],
                'stat_name': stat_names.get(e['stat']),
                'op': op_names[e['op']],
                'per_level': float(e['perLevel']),
                'levels': [float(x) for x in (e.get('levels') or [])],
            } for e in (u.get('effects') or [])],
            'requires': u.get('requires'),
            'requires_level': u.get('requiresLevel', 0),
            'also_requires': u.get('alsoRequires'),
            'needs_robot': bool(u.get('needsRobot')),
            'needs_vehicle': bool(u.get('needsVehicle')),
            'needs_factory': bool(u.get('needsFactory')),
            'needs_schlund': bool(u.get('needsSchlund')),
        })

    # ---- materials / scrap types (only what the planner needs)
    mats = load('materials.json')
    materials = [{'id': m['id'], 'name': en(m['displayName']), 'category': matcat_names[m['category']],
                  'value_per_kg': float(m['valuePerKg'])} for m in mats]

    # ---- products and jobs (GameDatabase.Load/Jobs @0x15684F0/0x1568110)
    prods = load('products.json')
    products = [{
        'id': p['id'], 'name': en(p['displayName']), 'stage': p['stage'], 'group': group_names.get(p['group'], str(p['group'])),
        'variant': p['variant'], 'seconds': float(p['printSeconds']), 'price': float(p['price']),
        'unlock_stat': p['unlockStat'], 'unlock_level': p['unlockLevel'], 'inputs': p.get('inputs') or [],
    } for p in prods]
    by_id = {p['id']: p for p in products}

    def jobs(stage, group):
        lst = sorted([p for p in products if p['stage'] == stage and p['group'] == group], key=lambda p: p['variant'])
        return [{'product': p['id'], 'seconds': p['seconds'], 'price': p['price'],
                 'inputs': [{'stage': by_id[i]['stage'], 'group': by_id[i]['group'], 'variant': by_id[i]['variant'],
                             'product': i} for i in p['inputs']]} for p in lst]

    job_lists = {'Printer': jobs(4, 'Plastic'), 'Assembly': jobs(4, 'Mixed'), 'Hightech': jobs(5, 'Mixed')}

    # ---- buildings
    blds = load('buildings.json')
    buildings = [{
        'id': b['id'], 'name': en(b['displayName']), 'description': en(b['description']),
        'kind': kind_names[b['kind']], 'machine': mach_names[b['machine']], 'sort_order': b['sortOrder'],
        'menu_group': en(b['menuGroup']), 'size_x': b['sizeX'], 'size_z': b['sizeZ'], 'cost': float(b['cost']),
        'requires': b.get('requires') or None, 'needs_maxed': b.get('needsMaxed') or [],
        'seconds': float(b['seconds']), 'value_factor': float(b['valueFactor']), 'height': float(b['height']),
    } for b in blds]

    # ---- recipes for single-input machines (Recipes.Takes @0x1328F50)
    machine_recipes = {
        'Shredder': {'in_stage': 0, 'in_group': 'by_setting', 'setting_groups': ['Metal', 'Plastic']},
        'Smelter': {'in_stage': 1, 'in_group': 'Metal'},
        'Former': {'in_stage': 1, 'in_group': 'Plastic'},
        'Mill': {'in_stage': 2, 'in_group': 'Metal'},
        'Extruder': {'in_stage': 2, 'in_group': 'Plastic'},
        'Printer': {'in_stage': 3, 'in_group': 'Plastic'},
    }

    factory = {
        'sim': {
            'size_x': 76, 'size_z': 45, 'max_step': 0.05, 'max_substeps': 10,
            'pass_seconds': 0.4, 'crane_grab_phase': 0.45, 'crane_drop_start': 0.5, 'crane_min_period': 0.5,
            'crane_starved_retry': 1.0, 'vault_pass_seconds': 0.6, 'bridge_max_gap': 4,
            'refinery_tank': 3, 'refinery_loads_per_drum': 960, 'fuel_seconds': 15.0, 'fuel_per_drum': 240,
            'refinery_min_seconds': 0.2, 'forge_seconds': 0.6, 'forge_min_seconds': 0.05,
            'raw_value': float(balance['craneLoadValue']), 'fuel_value': by_id.get('fuel', {}).get('price', 160.0),
            'default_settings': {'belt_speed': 1.5, 'machine_time': 1.0, 'crane_seconds': 12.0, 'vault_places': 12},
            'settings_from_stats': {'belt_speed': 37, 'machine_time': 38, 'crane_seconds': 41, 'vault_places': 60,
                                    'vault_places_fallback': 12},
            'dir_x': [0, 1, 0, -1], 'dir_z': [1, 0, -1, 0],
            'sorter_default_setting': 0x118, 'sorter_marker_bit': 0x100,
        },
        'deck': {
            'start_min_x': 30, 'start_max_x': 46, 'zone_width': 10, 'zone_split_z': 22, 'zone_count': 12,
            'deck_zones_stat': 36, 'landing': {'x0': 41, 'x1': 43, 'z0': 0, 'z1': 1},
            'world_min_x': -38, 'world_min_z': 9,
            'masts_world': {
                'corners': [[-37.7, 9.3], [37.7, 9.3], [-37.7, 53.7], [37.7, 53.7]],
                'north_z': 53.7, 'north_x': [-25.0, -12.5, 0.0, 12.5, 25.0],
                'south_z': 9.3, 'south_x': [-25.0, -9.0, 9.0, 25.0],
                'foot': 0.16, 'confidence': 'corners verified; inner x values from metadata pattern match',
            },
        },
        'placement': {
            'factory_access_stat': 35, 'crane_count_stat': 39, 'max_forges': 1,
            'crane_max_edge_distance': 8.0, 'crane_min_spacing': 9.99, 'crane_south_edge_min_abs_x': 15.0,
            'fits_under_bridge': ['Belt', 'Splitter', 'Sorter', 'Crossing', 'Merger'],
            'replaceable_on_belt': ['Splitter', 'Sorter', 'Crossing', 'Merger'],
            'demolish_refund': 1.0,
        },
        'crane_feed': {
            'crane_layers_stat': 40, 'crane_filter_stat': 64, 'ground_y': 98, 'depth_clamp': [2, 98],
            'jib_reach': 27.0, 'pit_offset': 9.0,
            'layer_floor_cell_y': [92, 82, 70, 58, 46, 34, 22, 0],
        },
        'economy': {'furnace_efficiency_stat': 20, 'price_percent_range': [100, 400]},
        'machine_recipes': machine_recipes,
        'job_lists': job_lists,
    }

    # ---- finds per heap layer (crane_scrap_tables.py model; JunkGrid.TypeAt / YardCraneFeed.Take)
    factory['finds'] = finds_per_layer()

    # ---- tool forge (ForgeDef "S", ForgeSystem.Needed/GoodFor/Took, ForgeGoods.Of/Matches)
    forge = load('Forge.json')
    factory['forge'] = {
        'take_seconds': float(forge['takeSeconds']),
        'goods': ['sheet', 'plate', 'filament', 'print', 'component', 'device', 'device_0', 'device_1',
                  'device_2', 'build_0', 'build_1'],
        'stages': [{'name': en(st['name']), 'description': en(st['description']),
                    'needs': [{'good': n['good'], 'count': n['count'], 'variant': n['variant']}
                              for n in st['needs']]} for st in forge['stages']],
        'colossus_stat': 113,
    }

    # ---- vault and refinery extras
    factory['vault'] = {
        # FactoryManager.ShootSticksFromVaults: with stat 130 VaultSticks >= 0.5 one data carrier
        # leaves a vault every 0.45 s while the stick station exists and StickStation.HasRoom.
        'sticks_stat': 130, 'shoot_seconds': 0.45,
    }
    factory['refinery'] = {
        # stat 128 RefineryFeed: OilPump.AddRefineries delivers drums automatically (rate not traced)
        'feed_stat': 128, 'tank': 3, 'granulate_per_drum': 960, 'fuel_per_drum': 240,
    }

    out = {
        'game': {'name': 'Lost Bitcoin', 'internal_name': 'Scrap Fortune', 'unity': '6000.3.25f1', 'save_version': 38},
        'stats': stats,
        'upgrades': upgrades,
        'buildings': buildings,
        'products': products,
        'materials': materials,
        'factory': factory,
    }
    with open(OUT, 'w', encoding='utf-8') as fh:
        json.dump(out, fh, indent=1, ensure_ascii=False)
    print(f'stats={len(stats)} upgrades={len(upgrades)} buildings={len(buildings)} products={len(products)} '
          f'materials={len(materials)} -> {os.path.normpath(OUT)}')


if __name__ == '__main__':
    main()
