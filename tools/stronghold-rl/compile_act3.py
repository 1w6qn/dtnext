"""Compile verified act3 source tables into a lossless, versioned catalogue.

This is the input-data stage, not a battle simulator or a trainable environment.
"""
import collections
import hashlib
import json

from bootstrap import WORK, VERSIONS, digest


def encode(value):
    return (json.dumps(value, ensure_ascii=False, sort_keys=True, indent=2, allow_nan=False) + chr(10)).encode('utf-8')


def source_sections(activity):
    target = VERSIONS['target']
    try:
        season = activity['activity']['AUTOCHESS'][target['activity']][target['version']]
        shared = activity['autoChessData']
        version = shared['versionInfoDict'][target['version']]
    except KeyError as error:
        raise ValueError('Missing versioned activity.AUTOCHESS act3 source layout') from error
    if version['activityId'] != target['activity']:
        raise ValueError('Activity and version do not agree')
    return season, shared


def assemble(activity):
    season, shared = source_sections(activity)
    bands = season['bandDataListDict']
    bonds = season['bondInfoDict']
    effects = season['effectInfoDataDict']
    characters = season['charChessDataDict']
    items = season['trapChessDataDict']
    garrisons = season['garrisonDataDict']
    modes = season['modeDataDict']
    checked = collections.Counter()
    null_lists = []

    def references(value, where):
        if value is None:
            null_lists.append(where)
            return ()
        if not isinstance(value, list):
            raise ValueError(f'Expected a source reference list at {where}')
        return value

    def require(domain, key, where):
        if key not in domain:
            raise ValueError(f'Unresolved source reference at {where}: {key}')
        checked[where.split(':', 1)[0]] += 1

    for key, band in bands.items():
        require(shared['bandDataDict'], key, f'bandMetadata:{key}')
        require(effects, band['effectId'], f'bandEffect:{key}')
    for key, bond in bonds.items():
        require(shared['bondInfoDict'], key, f'bondMetadata:{key}')
        require(effects, bond['effectId'], f'bondEffect:{key}')
    for key, chess in season['charShopChessDatas'].items():
        require(characters, key, f'normalCharacter:{key}')
        if chess.get('goldenChessId'):
            require(characters, chess['goldenChessId'], f'goldenCharacter:{key}')
    for key, item in season['trapShopChessDatas'].items():
        require(items, key, f'normalItem:{key}')
        if item.get('goldenItemId'):
            require(items, item['goldenItemId'], f'goldenItem:{key}')
    for key, character in characters.items():
        for bond in references(character['bondIds'], f'character:{key}:bondIds'):
            require(shared['bondInfoDict'], bond, f'characterBondMetadata:{key}')
        for garrison in references(character['garrisonIds'], f'character:{key}:garrisonIds'):
            require(garrisons, garrison, f'characterGarrison:{key}')
    for key, mode in modes.items():
        require(shared['turnInfoDataDict'], key, f'modeTurns:{key}')
        require(season['battleDataDict'], key, f'modeBattleTemplates:{key}')
        for bond in references(mode['activeBondIdList'], f'mode:{key}:activeBondIdList'):
            require(shared['bondInfoDict'], bond, f'modeBondMetadata:{key}')

    normalized_bands = {key: {'id': key, 'name': shared['bandDataDict'][key]['bandName'],
                              'effectId': row['effectId'], 'source': row}
                        for key, row in bands.items()}
    normalized_bonds = {key: {'id': key, 'name': row['name'], 'metadata': shared['bondInfoDict'][key],
                              'effectId': row['effectId'], 'source': row}
                        for key, row in bonds.items()}
    normalized_effects = {key: {'info': row,
                                'buffs': season['effectBuffInfoDataDict'].get(key),
                                'skill': season['skillInfoDataDict'].get(key),
                                'descriptionParameters': season['effectDescParamDataDict'].get(key)}
                          for key, row in effects.items()}
    buff_keys = collections.Counter(buff['key'] for key, rows in season['effectBuffInfoDataDict'].items()
                                    for buff in references(rows, f'effect:{key}:buffs'))
    vocabulary = {name: [None, *sorted(domain)] for name, domain in (
        ('bands', bands), ('seasonBonds', bonds), ('bondMetadata', shared['bondInfoDict']),
        ('characterInstances', characters), ('itemInstances', items), ('modes', modes),
        ('garrisons', garrisons), ('effects', effects))}
    payloads = {'season.json': season, 'shared.json': shared, 'bands.json': normalized_bands,
                'bonds.json': normalized_bonds, 'effects.json': normalized_effects,
                'vocabulary.json': vocabulary,
                'reference-checks.json': {'checks': dict(checked), 'effectBuffKeys': dict(buff_keys),
                                           'sourceNullLists': null_lists,
                                           'scope': 'Selected source joins only; not rule execution or complete graph validation'}}
    counts = {'bands': len(bands), 'seasonBonds': len(bonds),
              'bondMetadata': len(shared['bondInfoDict']), 'characterInstances': len(characters),
              'shopCharacters': len(season['charShopChessDatas']), 'itemInstances': len(items),
              'shopItems': len(season['trapShopChessDatas']), 'garrisons': len(garrisons),
              'effects': len(effects), 'modes': len(modes), 'stages': len(season['stageDatasDict']),
              'effectBuffKeys': len(buff_keys), 'checkedReferences': sum(checked.values())}
    return payloads, counts


def compile_catalogue():
    target = VERSIONS['target']
    source = WORK / 'data/act3/activity_table.json'
    provenance = json.loads((WORK / 'inputs.json').read_text(encoding='utf-8'))['inputs']['targetActivity']
    expected_url = (f"https://raw.githubusercontent.com/{target['dataRepository']}/"
                    f"{target['dataCommit']}/{target['activityTable']}")
    if provenance['url'] != expected_url or provenance['sha256'] != digest(source):
        raise RuntimeError('Target source does not match pinned provenance')
    payloads, counts = assemble(json.loads(source.read_text(encoding='utf-8')))
    encoded = {name: encode(value) for name, value in payloads.items()}
    hashes = {name: hashlib.sha256(value).hexdigest() for name, value in encoded.items()}
    identity = hashlib.sha256(encode({'files': hashes, 'sourceSha256': provenance['sha256'],
                                      'dataCommit': target['dataCommit']})).hexdigest()
    catalogue_id = f"{target['activity']}@{target['version']}-{identity[:16]}"
    manifest = {'schema': 'doctoratenext.act3-source-catalogue.v1', 'catalogueId': catalogue_id,
                'activity': target['activity'], 'version': target['version'], 'sourceFamily': 'AUTOCHESS',
                'source': {**provenance, 'commit': target['dataCommit']}, 'files': hashes, 'counts': counts,
                'inputCatalogueReady': True, 'targetEnvironmentReady': False, 'trainingAllowed': False,
                'unverified': ['character and enemy runtime stats', 'economy and effect execution',
                               'battle simulation', 'observation and action encoding', 'native parity']}
    encoded['manifest.json'] = encode(manifest)
    destination = WORK / 'data/act3/compiled' / catalogue_id
    if destination.exists():
        for name, contents in encoded.items():
            if not (destination / name).is_file() or (destination / name).read_bytes() != contents:
                raise RuntimeError(f'Existing catalogue drifted: {destination / name}')
    else:
        destination.mkdir(parents=True)
        for name, contents in encoded.items():
            with (destination / name).open('xb') as stream:
                stream.write(contents)
    report = {'catalogueId': catalogue_id, 'manifest': str(destination / 'manifest.json'),
              'counts': counts, 'inputCatalogueReady': True, 'targetEnvironmentReady': False}
    output = WORK / 'reports/act3-catalogue.json'
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_bytes(encode(report))
    return report


if __name__ == '__main__':
    print(json.dumps(compile_catalogue(), ensure_ascii=False, indent=2))
