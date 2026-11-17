"""Pinned act3 roster inputs, offline assembly, and isolated engine body checks.

This does not construct GameData or unlock act3 training. The upstream unit
builder is reused only for character bodies, never for old economy defaults.
"""
from __future__ import annotations

import concurrent.futures
import hashlib
import json
import re
import shutil
import subprocess
import tempfile
import zipfile
from pathlib import Path, PurePosixPath

from bootstrap import WORK, VERSIONS, digest, download
from compile_act3 import compile_catalogue, encode, source_sections


HERE = Path(__file__).resolve().parent
TABLES = {
    'characters': 'excel/character_table.json',
    'skills': 'excel/skill_table.json',
    'ranges': 'excel/range_table.json',
    'uniequip': 'excel/uniequip_table.json',
    'battleEquip': 'excel/battle_equip_table.json',
    'patches': 'excel/char_patch_table.json',
}
INPUT_SCHEMA = 'doctoratenext.act3-runtime-inputs.v1'
RUNTIME_SCHEMA = 'doctoratenext.act3-roster-build.v1'


def source_url(relative):
    target = VERSIONS['target']
    return (f"https://raw.githubusercontent.com/{target['dataRepository']}/"
            f"{target['dataCommit']}/zh_CN/gamedata/{relative}")


def input_path(relative):
    return WORK / 'data/act3/tables' / VERSIONS['target']['dataCommit'] / relative


def inputs_manifest():
    return WORK / 'data/act3/runtime-inputs.json'


def fetch_inputs():
    """Fetch immutable tables; preserve each byte/hash/source receipt."""
    # Also verifies the activity-table URL and hash before requesting other data.
    catalogue = compile_catalogue()

    def fetch_one(item):
        key, relative = item
        path = input_path(relative)
        receipt = download(source_url(relative), path)
        value = json.loads(path.read_text(encoding='utf-8'))
        if not isinstance(value, dict) or not value:
            raise RuntimeError(f'Invalid runtime input table: {relative}')
        print(f"Verified {key}: {receipt['bytes']} bytes", flush=True)
        return key, {**receipt, 'path': path.relative_to(WORK).as_posix()}

    with concurrent.futures.ThreadPoolExecutor(max_workers=3) as pool:
        sources = dict(pool.map(fetch_one, TABLES.items()))
    manifest = {'schema': INPUT_SCHEMA, 'dataCommit': VERSIONS['target']['dataCommit'],
                'catalogueId': catalogue['catalogueId'], 'inputs': sources}
    inputs_manifest().write_bytes(encode(manifest))
    return {'runtimeInputsReady': True, 'manifest': str(inputs_manifest()),
            'tables': len(sources), 'downloadedBytes': sum(v['bytes'] for v in sources.values()),
            'targetEnvironmentReady': False, 'trainingAllowed': False}


def verified_inputs():
    saved = json.loads(inputs_manifest().read_text(encoding='utf-8'))
    if saved.get('schema') != INPUT_SCHEMA or saved.get('dataCommit') != VERSIONS['target']['dataCommit']:
        raise RuntimeError('Runtime input manifest does not match the pinned data version')
    if set(saved.get('inputs', {})) != set(TABLES):
        raise RuntimeError('Runtime input manifest has an unexpected table set')
    paths = {}
    for key, relative in TABLES.items():
        path = input_path(relative)
        row = saved['inputs'][key]
        receipt = json.loads(path.with_name(path.name + '.provenance.json').read_text(encoding='utf-8'))
        expected = {'url': source_url(relative), 'sha256': digest(path), 'bytes': path.stat().st_size}
        if row != {**expected, 'path': path.relative_to(WORK).as_posix()} or receipt != expected:
            raise RuntimeError(f'Runtime input differs from pinned provenance: {relative}')
        paths[key] = str(path.resolve())
    return saved, paths


def verified_upstream(engine=False):
    """Verify the entire imported source closure against the fixed ZIP bytes."""
    baseline = VERSIONS['baseline']
    commit = baseline['gameCommit']
    archive = WORK / 'downloads' / f'game-{commit}.zip'
    provenance = json.loads((WORK / 'inputs.json').read_text(encoding='utf-8'))['inputs']['game']
    url = f"https://codeload.github.com/{baseline['gameRepository']}/zip/{commit}"
    if provenance.get('commit') != commit or provenance.get('url') != url or digest(archive) != provenance['sha256']:
        raise RuntimeError('Upstream archive does not match pinned provenance')
    root = WORK / 'sources/game'
    pending = ['server/plugins/officialUnitBuilder.js', 'shared/standIn.js', 'package.json']
    files = {}
    prefix = f"{baseline['gameRepository'].split('/')[-1]}-{commit}/"
    import_pattern = re.compile(r'(?:\bfrom\s*|\bimport\s*\(?\s*)[\'\"]([^\'\"]+)[\'\"]')
    with zipfile.ZipFile(archive) as zipped:
        if engine:
            # Covers the engine's dynamic imports as well as the body builder.
            # No rewritten working-copy modules are accepted by this probe.
            pending = [name[len(prefix):] for name in zipped.namelist()
                       if name.startswith(prefix) and name.endswith(('.js', '.mjs', '/package.json'))]
        while pending:
            relative = pending.pop()
            if relative in files:
                continue
            path = root / relative
            contents = path.read_bytes()
            if contents != zipped.read(prefix + relative):
                raise RuntimeError(f'Pristine upstream source drifted: {relative}')
            files[relative] = hashlib.sha256(contents).hexdigest()
            if engine or path.suffix != '.js':
                continue
            for dependency in import_pattern.findall(contents.decode('utf-8')):
                if not dependency.startswith('.'):
                    raise RuntimeError(f'Unexpected nonlocal unit-builder import: {dependency}')
                resolved = (path.parent / dependency).resolve()
                if not resolved.is_relative_to(root.resolve()):
                    raise RuntimeError('Unit-builder import escapes pinned source')
                pending.append(resolved.relative_to(root.resolve()).as_posix())
    return {'commit': commit, 'archiveSha256': provenance['sha256'], 'files': files}


def validate_roster_output(output, season):
    expected_ids = set(season['charChessDataDict'])
    operators = diy = 0
    for rank in range(6):
        wrapper = json.loads((output / f'chess-pot{rank}.json').read_text(encoding='utf-8'))
        if (wrapper.get('schema') != 'doctoratenext.act3-derived-roster.v1'
                or wrapper.get('activity') != VERSIONS['target']['activity']
                or wrapper.get('version') != VERSIONS['target']['version']
                or wrapper.get('potentialRank') != rank
                or wrapper.get('trainingAllowed') is not False
                or wrapper.get('targetEnvironmentReady') is not False):
            raise RuntimeError('Derived roster has incorrect identity or readiness flags')
        chess = wrapper['chess']
        if set(chess) != expected_ids:
            raise RuntimeError('Derived roster silently omitted or added a source instance')
        for key, rec in chess.items():
            base_id = season['chessNormalIdLookupDict'].get(key, key)
            shop = season['charShopChessDatas'][base_id]
            if rec['isDiy']:
                if shop['chessType'] != 'DIY' or rec.get('stats') is not None:
                    raise RuntimeError(f'DIY slot has a fabricated body: {key}')
                if rank == 0:
                    diy += 1
                continue
            body_char_id = shop.get('tmplId') or shop['charId']
            if rec['charId'] != body_char_id or not rec.get('stats') or not rec.get('skill'):
                raise RuntimeError(f'Derived record lost its source character/default skill: {key}')
            if any('trigger' in skill for skill in [rec['skill'], *rec['skills']]):
                raise RuntimeError('Unverified upstream skill triggers leaked into deliverable records')
            if rank == 0:
                operators += 1
        # Refuse NaN/Infinity anywhere in a candidate runtime payload.
        encode(wrapper)
    return {'sourceInstances': len(expected_ids), 'operatorInstances': operators,
            'diyPlaceholders': diy, 'potentialRanks': 6, 'derivedOperatorBodies': operators * 6}


def publish_roster(stage, manifest):
    """Publish immutable content addressed output; reject any existing drift."""
    runtime_id = manifest['runtimeId']
    destination = WORK / 'data/act3/runtime' / runtime_id
    (stage / 'manifest.json').write_bytes(encode(manifest))
    names = {*manifest['files'], 'manifest.json'}
    if destination.exists():
        if {p.name for p in destination.iterdir()} != names:
            raise RuntimeError('Existing derived roster has unexpected files')
        for name in sorted(names):
            if (destination / name).read_bytes() != (stage / name).read_bytes():
                raise RuntimeError(f'Existing derived roster drifted: {name}')
    else:
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copytree(stage, destination)
    return destination


def compile_roster():
    catalogue = compile_catalogue()
    inputs, paths = verified_inputs()
    if inputs['catalogueId'] != catalogue['catalogueId']:
        raise RuntimeError('Runtime tables were prepared for a different input catalogue')
    upstream = verified_upstream()
    paths['activity'] = str((WORK / 'data/act3/activity_table.json').resolve())
    season, _ = source_sections(json.loads(Path(paths['activity']).read_text(encoding='utf-8')))
    request = {'schema': 'doctoratenext.act3-roster-request.v1',
               'gameRoot': str((WORK / 'sources/game').resolve()),
               'activity': VERSIONS['target']['activity'], 'version': VERSIONS['target']['version'],
               'inputs': paths}
    adapter_files = {name: digest(HERE / name) for name in ('act3_runtime.py', 'compile_roster_act3.mjs')}
    (WORK / 'builds').mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='act3-roster-', dir=WORK / 'builds') as temporary:
        scratch = Path(temporary)
        request_file = scratch / 'request.json'
        request_file.write_bytes(encode(request))
        output = scratch / 'output'
        result = subprocess.run(['node', str(HERE / 'compile_roster_act3.mjs'), str(request_file), str(output)],
                                capture_output=True, text=True, encoding='utf-8', timeout=120)
        log = WORK / 'reports/act3-roster-build.log'
        log.write_text(result.stdout + result.stderr, encoding='utf-8')
        if result.returncode:
            raise RuntimeError(f'Offline act3 roster build failed; inspect {log}: {result.stderr[-2000:]}')
        counts = validate_roster_output(output, season)
        expected_files = {f'chess-pot{rank}.json' for rank in range(6)} | {'diagnostics.json'}
        if {p.name for p in output.iterdir()} != expected_files:
            raise RuntimeError('Unexpected derived roster output files')
        files = {name: digest(output / name) for name in sorted(expected_files)}
        identity = {'catalogueId': catalogue['catalogueId'], 'inputs': inputs,
                    'upstreamBuilder': upstream, 'adapters': adapter_files, 'files': files}
        source_hash = hashlib.sha256(encode(identity)).hexdigest()
        runtime_id = f"{request['activity']}@{request['version']}-{source_hash[:16]}"
        manifest = {'schema': RUNTIME_SCHEMA, 'runtimeId': runtime_id, **identity, 'counts': counts,
                    'activity': request['activity'], 'version': request['version'],
                    'derivedRosterReady': True, 'targetEnvironmentReady': False, 'trainingAllowed': False,
                    'triggerReadiness': False, 'tokenRuntimeReady': False, 'nativeParityVerified': False,
                    'scope': 'Character bodies with explicit potentials; no match, economy or effect execution'}
        destination = publish_roster(output, manifest)
    report = {'runtimeId': runtime_id, 'manifest': str(destination / 'manifest.json'),
              'directory': str(destination), 'counts': counts,
              'derivedRosterReady': True, 'targetEnvironmentReady': False, 'trainingAllowed': False}
    (WORK / 'reports/act3-roster.json').write_bytes(encode(report))
    return report


def probe_bodies():
    report = json.loads((WORK / 'reports/act3-roster.json').read_text(encoding='utf-8'))
    destination = Path(report['directory']).resolve()
    expected_root = (WORK / 'data/act3/runtime').resolve()
    if destination.parent != expected_root:
        raise RuntimeError('Roster report points outside the immutable runtime directory')
    manifest = json.loads((destination / 'manifest.json').read_text(encoding='utf-8'))
    if manifest.get('schema') != RUNTIME_SCHEMA or manifest['runtimeId'] != report['runtimeId']:
        raise RuntimeError('Roster report and build manifest disagree')
    inputs, _ = verified_inputs()
    catalogue = compile_catalogue()
    if inputs != manifest['inputs'] or catalogue['catalogueId'] != manifest['catalogueId']:
        raise RuntimeError('Derived roster provenance differs from current pinned inputs')
    upstream = verified_upstream(engine=True)
    for name, sha in manifest['files'].items():
        if PurePosixPath(name).name != name or digest(destination / name) != sha:
            raise RuntimeError(f'Derived roster drifted before probe: {name}')
    request = {'schema': 'doctoratenext.act3-roster-request.v1',
               'gameRoot': str((WORK / 'sources/game').resolve()),
               'activity': VERSIONS['target']['activity'], 'version': VERSIONS['target']['version']}
    with tempfile.TemporaryDirectory(prefix='act3-probe-', dir=WORK / 'builds') as temporary:
        request_path = Path(temporary) / 'request.json'
        scratch_output = Path(temporary) / 'body-probe.json'
        request_path.write_bytes(encode(request))
        result = subprocess.run(['node', str(HERE / 'probe_act3_bodies.mjs'), str(request_path),
                                 str(destination), str(scratch_output)],
                                capture_output=True, text=True, encoding='utf-8', timeout=180)
        log = WORK / 'reports/act3-body-probe.log'
        log.write_text(result.stdout + result.stderr, encoding='utf-8')
        if result.returncode:
            raise RuntimeError(f'Isolated body probe failed; inspect {log}: {result.stderr[-2000:]}')
        checked = json.loads(scratch_output.read_text(encoding='utf-8'))
    if (checked.get('status') != 'passed' or checked.get('errors') != 0
            or checked.get('targetEnvironmentReady') is not False
            or checked.get('trainingAllowed') is not False
            or checked.get('nativeParityVerified') is not False
            or checked.get('probedBodies') != manifest['counts']['derivedOperatorBodies']
            or checked.get('completedRuns') != 2 * checked['probedBodies']
            or checked.get('totalTicks') != checked['completedRuns'] * checked['ticksPerRun']):
        raise RuntimeError('Body probe did not satisfy bounded integration checks')
    provenance = {'runtimeId': report['runtimeId'], 'runtimeManifestSha256': digest(destination / 'manifest.json'),
                  'engine': upstream, 'probeSha256': digest(HERE / 'probe_act3_bodies.mjs')}
    sealed = {**checked, 'provenance': provenance}
    content = encode(sealed)
    probe_id = hashlib.sha256(content).hexdigest()[:16]
    output = WORK / 'reports' / f'act3-body-probe-{probe_id}.json'
    if output.exists():
        if output.read_bytes() != content:
            raise RuntimeError('Existing body probe report drifted')
    else:
        with output.open('xb') as stream:
            stream.write(content)
    summary_keys = ('status', 'activity', 'version', 'source', 'probedBodies', 'completedRuns', 'totalTicks',
                    'errors', 'effectiveStatDifferences', 'targetEnvironmentReady', 'trainingAllowed',
                    'nativeParityVerified', 'evidenceSha256')
    summary = {key: checked[key] for key in summary_keys}
    summary.update({'report': str(output), 'runtimeId': report['runtimeId'],
                    'engineSourceFiles': len(upstream['files'])})
    (WORK / 'reports/act3-body-probe.json').write_bytes(encode(summary))
    return summary
