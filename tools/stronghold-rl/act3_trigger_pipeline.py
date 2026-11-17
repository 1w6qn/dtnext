"""Compile explicit experimental trigger plans and seal controller-fixture evidence.

No native default list, condition composition or timing semantics are asserted.
This module cannot unlock the match environment or training entrypoint.
"""
from __future__ import annotations

import hashlib
import json
import subprocess
import tempfile
from pathlib import Path, PurePosixPath

from act3_runtime import HERE, verified_inputs, verified_upstream, RUNTIME_SCHEMA
from bootstrap import WORK, VERSIONS, digest
from compile_act3 import compile_catalogue, encode


POLICY = 'experimental-guarded-any'
PLAN_SCHEMA = 'doctoratenext.act3-trigger-plans.v1'
BUILD_SCHEMA = 'doctoratenext.act3-trigger-build.v1'
FALSE_FLAGS = ('executionEnabled', 'nativeParityVerified', 'trainingAllowed', 'targetEnvironmentReady')


def read_json(path):
    return json.loads(path.read_text(encoding='utf-8'))


def immutable_files(directory, files):
    for name, sha in files.items():
        if (not isinstance(name, str) or not name or name in ('.', '..')
                or PurePosixPath(name).name != name or Path(name).name != name or ':' in name or '\\' in name):
            raise RuntimeError('Unsafe immutable artifact filename')
        if digest(directory / name) != sha:
            raise RuntimeError(f'Immutable act3 artifact drifted: {name}')


def sealed_roster():
    index = read_json(WORK / 'reports/act3-roster.json')
    directory = Path(index['directory']).resolve()
    if directory.parent != (WORK / 'data/act3/runtime').resolve() or directory.name != index['runtimeId']:
        raise RuntimeError('Roster index points outside the sealed runtime directory')
    manifest = read_json(directory / 'manifest.json')
    if (manifest.get('schema') != RUNTIME_SCHEMA or manifest.get('runtimeId') != index['runtimeId']
            or manifest.get('trainingAllowed') is not False or manifest.get('targetEnvironmentReady') is not False):
        raise RuntimeError('Invalid sealed roster identity/readiness')
    expected_files = {f'chess-pot{rank}.json' for rank in range(6)} | {'diagnostics.json'}
    if set(manifest.get('files', {})) != expected_files:
        raise RuntimeError('Sealed roster has an unexpected payload set')
    immutable_files(directory, manifest['files'])
    inputs, paths = verified_inputs()
    catalogue = compile_catalogue()
    if manifest['inputs'] != inputs or manifest['catalogueId'] != catalogue['catalogueId']:
        raise RuntimeError('Sealed roster differs from current pinned source provenance')
    verified_upstream()
    paths['activity'] = str((WORK / 'data/act3/activity_table.json').resolve())
    return directory, manifest, paths


def validate_plans(payload, roster, shared):
    if (payload.get('schema') != PLAN_SCHEMA or payload.get('policy') != POLICY
            or payload.get('activity') != VERSIONS['target']['activity']
            or payload.get('version') != VERSIONS['target']['version']
            or any(payload.get(key) is not False for key in FALSE_FLAGS)):
        raise RuntimeError('Invalid experimental trigger identity/readiness flags')
    if payload.get('selectorEvidence') != 'experimental-assumption':
        raise RuntimeError('Unproven selector precedence must remain an explicit experimental assumption')
    if payload.get('sourceRows') != shared['skillTriggerDataList']:
        raise RuntimeError('Compiled trigger source arrays/rows were altered')
    expected = {f"{key}#{skill['index']}": (record, skill)
                for key, record in roster['chess'].items() if not record['isDiy']
                for skill in record['skills']}
    plans = payload['plans']
    if set(plans) != set(expected) or payload['counts']['plans'] != len(expected):
        raise RuntimeError('Trigger plans omitted or added a roster skill')
    for key, (record, skill) in expected.items():
        plan = plans[key]
        if (plan['chessId'] != record['chessId'] or plan['charId'] != record['charId']
                or plan['skillId'] != skill['skillId'] or plan['skillIndex'] != skill['index']
                or plan['skillType'] != skill['skillType'] or plan.get('policy') != POLICY
                or any(plan.get(flag) is not False for flag in ('executionEnabled', 'nativeParityVerified', 'trainingAllowed'))):
            raise RuntimeError(f'Trigger plan identity or safety state differs from source: {key}')
        if plan['status'] == 'experimental-supported':
            if plan['blockedReasons'] or plan['skillType'] != 'MANUAL' or not plan['conditions']:
                raise RuntimeError('Experimental supported plan contains unresolved requirements')
        elif plan['status'] == 'blocked':
            if not plan['blockedReasons']:
                raise RuntimeError('Blocked trigger plan must explain the unresolved requirement')
        elif plan['status'] == 'native-auto-or-passive':
            if skill['skillType'] not in ('AUTO', 'PASSIVE'):
                raise RuntimeError('Manual skill cannot be reclassified as native AUTO/PASSIVE')
        else:
            raise RuntimeError('Unknown trigger execution status')
    encode(payload)
    return payload['counts']


def write_immutable(destination, payloads):
    if destination.exists():
        if {p.name for p in destination.iterdir()} != set(payloads):
            raise RuntimeError('Existing trigger output file set drifted')
        for name, contents in payloads.items():
            if (destination / name).read_bytes() != contents:
                raise RuntimeError(f'Existing trigger output drifted: {name}')
    else:
        destination.mkdir(parents=True)
        for name, contents in payloads.items():
            with (destination / name).open('xb') as stream:
                stream.write(contents)


def request_for(paths):
    return {'schema': 'doctoratenext.act3-roster-request.v1',
            'activity': VERSIONS['target']['activity'], 'version': VERSIONS['target']['version'],
            'inputs': paths, 'gameRoot': str((WORK / 'sources/game').resolve())}


def run_node(arguments, log, timeout=180):
    result = subprocess.run(['node', *(str(x) for x in arguments)], capture_output=True,
                            text=True, encoding='utf-8', timeout=timeout)
    log.write_text(result.stdout + result.stderr, encoding='utf-8')
    if result.returncode:
        raise RuntimeError(f'Act3 trigger command failed; inspect {log}: {result.stderr[-1600:]}')


def compile_triggers(native_defaults=False):
    roster_dir, roster_manifest, paths = sealed_roster()
    request = request_for(paths)
    if native_defaults:
        from native_client import verified_trigger_evidence
        request['nativeTriggerEvidence'] = verified_trigger_evidence()
    (WORK / 'builds').mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='act3-trigger-build-', dir=WORK / 'builds') as temporary:
        scratch = Path(temporary)
        request_path = scratch / 'request.json'
        request_path.write_bytes(encode(request))
        output = scratch / 'output'
        run_node([HERE / 'compile_act3_triggers.mjs', request_path, roster_dir, output],
                 WORK / 'reports/act3-triggers-build.log')
        payload = read_json(output / 'trigger-plans.json')
        counts = validate_plans(payload, read_json(roster_dir / 'chess-pot0.json'),
                                read_json(Path(paths['activity']))['autoChessData'])
        raw = (output / 'trigger-plans.json').read_bytes()
    provenance = {'runtimeId': roster_manifest['runtimeId'], 'runtimeManifestSha256': digest(roster_dir / 'manifest.json'),
                  'activitySha256': digest(Path(paths['activity'])), 'rangesSha256': digest(Path(paths['ranges'])),
                  'adapters': {name: digest(HERE / name)
                               for name in ('act3_trigger_pipeline.py', 'compile_act3_triggers.mjs')}}
    if native_defaults:
        provenance['nativeTriggerEvidence'] = request['nativeTriggerEvidence']
    files = {'trigger-plans.json': hashlib.sha256(raw).hexdigest()}
    identity = hashlib.sha256(encode({'provenance': provenance, 'files': files})).hexdigest()[:16]
    trigger_id = f"{request['activity']}@{request['version']}-{identity}"
    manifest = {'schema': BUILD_SCHEMA, 'triggerId': trigger_id, 'provenance': provenance,
                'files': files, 'counts': counts, 'policy': POLICY, **{flag: False for flag in FALSE_FLAGS}}
    destination = WORK / 'data/act3/triggers' / trigger_id
    write_immutable(destination, {'trigger-plans.json': raw, 'manifest.json': encode(manifest)})
    report = {'triggerId': trigger_id, 'directory': str(destination), 'manifest': str(destination / 'manifest.json'),
              'counts': counts, 'policy': POLICY, **{flag: False for flag in FALSE_FLAGS}}
    (WORK / 'reports/act3-triggers.json').write_bytes(encode(report))
    return report


def probe_triggers(experimental=False):
    if not experimental:
        raise SystemExit('Trigger composition is unverified; this probe requires --experimental. Training remains blocked.')
    roster_dir, roster_manifest, paths = sealed_roster()
    index = read_json(WORK / 'reports/act3-triggers.json')
    trigger_dir = Path(index['directory']).resolve()
    if trigger_dir.parent != (WORK / 'data/act3/triggers').resolve() or trigger_dir.name != index['triggerId']:
        raise RuntimeError('Trigger report points outside its sealed directory')
    manifest = read_json(trigger_dir / 'manifest.json')
    if (manifest.get('schema') != BUILD_SCHEMA or manifest.get('triggerId') != index['triggerId']
            or any(manifest.get(flag) is not False for flag in FALSE_FLAGS)):
        raise RuntimeError('Invalid trigger artifact identity/readiness')
    if set(manifest.get('files', {})) != {'trigger-plans.json'}:
        raise RuntimeError('Unexpected trigger artifact payload set')
    if (manifest['provenance']['runtimeId'] != roster_manifest['runtimeId']
            or manifest['provenance']['runtimeManifestSha256'] != digest(roster_dir / 'manifest.json')):
        raise RuntimeError('Trigger plans refer to another roster')
    immutable_files(trigger_dir, manifest['files'])
    plans = read_json(trigger_dir / 'trigger-plans.json')
    counts = validate_plans(plans, read_json(roster_dir / 'chess-pot0.json'),
                            read_json(Path(paths['activity']))['autoChessData'])
    engine = verified_upstream(engine=True)
    request = {**request_for(paths), 'experimentalPolicy': POLICY}
    with tempfile.TemporaryDirectory(prefix='act3-trigger-probe-', dir=WORK / 'builds') as temporary:
        scratch = Path(temporary)
        request_path = scratch / 'request.json'
        request_path.write_bytes(encode(request))
        output = scratch / 'probe.json'
        run_node([HERE / 'probe_act3_triggers.mjs', request_path, roster_dir,
                  trigger_dir / 'trigger-plans.json', output], WORK / 'reports/act3-trigger-probe.log')
        result = read_json(output)
    expected_cases = counts['experimentalSupportedManual'] * roster_manifest['counts']['potentialRanks']
    if (result.get('schema') != 'doctoratenext.act3-trigger-probe.v1' or result.get('status') != 'passed'
            or result.get('errors') != 0 or result.get('scope') != 'scripted-controller-state-fixture'
            or result.get('syntheticFacts') is not True or result.get('actualSkillEffectsExecuted') is not False
            or any(result.get(flag) is not False for flag in ('nativeParityVerified', 'trainingAllowed', 'targetEnvironmentReady'))
            or result.get('probedSkillRanks') != expected_cases or result.get('completedRuns') != 2 * expected_cases
            or result.get('supportedManualPlans') != counts['experimentalSupportedManual']
            or result.get('blockedManualPlans') != counts['blockedManual']
            or result.get('nativeAutoOrPassivePlans') != counts['nativeAutoOrPassive']):
        raise RuntimeError('Experimental trigger fixture result failed its execution/scope checks')
    result['provenance'] = {'triggerId': index['triggerId'], 'triggerManifestSha256': digest(trigger_dir / 'manifest.json'),
                            'runtimeId': roster_manifest['runtimeId'], 'engine': engine,
                            'adapters': {name: digest(HERE / name) for name in
                                         ('act3_skill_runtime.mjs', 'probe_act3_triggers.mjs', 'probe_act3_bodies.mjs')}}
    contents = encode(result)
    identity = hashlib.sha256(contents).hexdigest()[:16]
    output = WORK / 'reports' / f'act3-trigger-probe-{identity}.json'
    if output.exists():
        if output.read_bytes() != contents:
            raise RuntimeError('Existing trigger fixture report drifted')
    else:
        with output.open('xb') as stream:
            stream.write(contents)
    keys = ('status', 'scope', 'syntheticFacts', 'actualSkillEffectsExecuted', 'supportedManualPlans',
            'blockedManualPlans', 'nativeAutoOrPassivePlans', 'probedSkillRanks', 'completedRuns',
            'runtimeChecks', 'errors', 'evidenceSha256', 'nativeParityVerified', 'trainingAllowed', 'targetEnvironmentReady')
    summary = {key: result[key] for key in keys}
    summary.update({'triggerId': index['triggerId'], 'runtimeId': roster_manifest['runtimeId'], 'report': str(output)})
    (WORK / 'reports/act3-trigger-probe.json').write_bytes(encode(summary))
    return summary
