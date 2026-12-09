"""Compose two externally anchored runtime components into a new directory.

Development/packaging tool; does not build, install or launch a product UI/Core.
The independently pinned Start inspector owns the complete runtime layout check.
"""
import argparse
import ctypes
import functools
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

LIMIT = 4 * 1024 * 1024
VISUAL_PROFILE = 'V15VisualBoundary1'
# Frozen external Readonly384b native input; no new wire keys or file roles.
READONLY_LEAVES = {
    'ui-readonly/openrevo_native_bridge.dll': (365056, '11b0ea06c435bbc1fe4b04d00f89554a30bb1c3e7b14e4062b047d18e88f6808', 'native-library'),
    'ui-readonly/projection-contract-manifest.json': (385, '59602461c17783dc8e051e7392c1b6135676108a54b9d994fa9b22b39c0b5fd9', 'resource'),
    'ui-readonly/sensor-contract-manifest.json': (946, '459096f165e352d2521b972b90c8e4d221092516b2b4ae6939cd41e8439b05d9', 'resource'),
}
CONTRACT_KEYS = ('assembly_name', 'namespace', 'profile', 'device_protocol',
                 'frontend_contract', 'schema_sha256', 'generator_sha256',
                 'artifact_sha256', 'input_manifest_sha256', 'target_framework')
PROOFS = ('source', 'compilation', 'dependency', 'verification')
PROOF_ROLES = ('source-provenance', 'build-evidence', 'build-evidence', 'verification-evidence')
NOTICE_KEYS = ('format_version', 'requirement', 'kind', 'component', 'input_id',
               'source_root', 'manifest', 'proof_root', 'proofs', 'eligibleForComposition',
               'p1Passed', 'implementationComplete', 'productComplete', 'limitations')
START_FILES = ('OpenRevo.Start.exe', 'OpenRevo.Start.dll',
               'OpenRevo.Start.deps.json', 'OpenRevo.Start.runtimeconfig.json')
RESERVED = ('core-manifest.json', 'ui-payload-manifest.json', 'composition-manifest.json')
STATE = ('plugins', 'data', 'maintenance', 'resident-data', 'resident-storage',
         'resident-data.location.json', 'data.location.json',
         'data.location.json.committed', 'launch-owner.sid')


def need(ok, message):
    if not ok:
        raise ValueError(message)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def keys(obj, names):
    need(type(obj) is dict and set(obj) == set(names), 'Unexpected object keys')
    return obj


def text(value):
    need(type(value) is str and not any(c in value for c in '\0\r\n|'), 'Invalid text')
    value.encode('utf-8', errors='strict')
    return value


def integer(value, positive=False):
    need(type(value) is int and (value > 0 if positive else value >= 0), 'Invalid byte count')
    return value


def hash_text(value):
    need(type(value) is str and len(value) == 64 and all(c in '0123456789abcdef' for c in value), 'Invalid SHA256')
    return value


def compare(a, b, ignore_case):
    # Windows ordinal comparison, without Python Unicode casefold expansions.
    fn = ctypes.windll.kernel32.CompareStringOrdinal
    fn.argtypes = (ctypes.c_wchar_p, ctypes.c_int, ctypes.c_wchar_p, ctypes.c_int, ctypes.c_int)
    fn.restype = ctypes.c_int
    result = fn(a, len(a.encode('utf-16-le')) // 2, b, len(b.encode('utf-16-le')) // 2, ignore_case)
    need(result in (1, 2, 3), 'Windows ordinal comparison failed')
    return result - 2


def relative(value):
    text(value)
    need(value and not value.startswith('/') and '\\' not in value, 'Expected slash relative path')
    for part in value.split('/'):
        need(part and part not in ('.', '..') and not part.endswith(('.', ' '))
             and not any(ord(c) < 32 or c in '<>:"|?*' for c in part), 'Invalid path segment')
        stem = part.split('.')[0].rstrip(' ').upper()
        need(stem not in ('CON', 'PRN', 'AUX', 'NUL', 'CONIN$', 'CONOUT$')
             and not (len(stem) == 4 and stem[:3] in ('COM', 'LPT') and stem[-1] in '123456789¹²³'), 'Device name')
    return value


def ordinary(raw, directory=False):
    raw = os.fspath(raw)
    need(Path(raw).is_absolute() and all(p not in ('.', '..') for p in raw.replace('\\', '/').split('/')), 'Expected raw absolute path without dot segments')
    p = Path(raw)
    for item in (p, *p.parents):
        stat = item.lstat()
        need(not stat.st_file_attributes & 0x400, 'Reparse point in path: ' + str(item))
        need(item.is_dir() if item != p or directory else item.is_file(), 'Wrong file kind: ' + str(item))
    return p


def checked_bytes(path, anchor, limit=None):
    keys(anchor, ('path', 'bytes', 'sha256'))
    size = integer(anchor['bytes'], True)
    hash_text(anchor['sha256'])
    need(limit is None or size <= limit, 'Metadata exceeds read limit')
    p = ordinary(path)
    with p.open('rb') as stream:
        need(os.fstat(stream.fileno()).st_size == size, 'Input length differs: ' + str(p))
        raw = stream.read(size + 1)
    need(len(raw) == size and digest(raw) == anchor['sha256'], 'Input identity differs: ' + str(p))
    return raw


def json_value(raw):
    need(raw and not raw.startswith(b'\xef\xbb\xbf') and b'\r' not in raw, 'Expected UTF8/no BOM/LF')
    def pairs(items):
        out = {}
        for k, v in items:
            need(k not in out, 'Duplicate JSON key: ' + k)
            out[k] = v
        return out
    def invalid_constant(_):
        raise ValueError('Nonfinite JSON number')
    return json.loads(raw.decode('utf-8'), object_pairs_hook=pairs, parse_constant=invalid_constant)


def encoded(obj):
    return (json.dumps(obj, ensure_ascii=False, indent=2, allow_nan=False) + '\n').encode('utf-8')


def identity(manifest):
    ui = manifest['component'] == 'ui'
    lines = ['runtime-component-id-v1']
    for k in ('format_version', 'component', 'public_version', 'internal_version'):
        lines.append(k + '|' + str(manifest[k]))
    for k in ('variant', 'frontend_assembly_name'):
        lines.append(k + '|' + (text(manifest[k]) if ui else ''))
    for role in ('full', 'mini'):
        for k in ('runtime_kind', 'executable'):
            lines.append('roles.' + role + '.' + k + '|' + (text(manifest['roles'][role][k]) if ui else ''))
    contract = manifest['required_contract' if ui else 'contract']
    for k in CONTRACT_KEYS:
        value = contract[k]
        need(type(value) is (int if k in ('device_protocol', 'frontend_contract') else str), 'Contract field type differs')
        lines.append('contract.' + k + '|' + (str(value) if type(value) is int else text(value)))
    lines.append('files')
    for f in sorted(manifest['files'], key=lambda f: f['path'].encode('utf-16-be')):
        lines.append('|'.join((f['path'], str(f['bytes']), f['sha256'], f['role'])))
    for line in lines:
        need('\0' not in line and '\r' not in line and '\n' not in line, 'Invalid identity line')
    return ('ui-v1-' if ui else 'core-v1-') + digest(('\n'.join(lines) + '\n').encode('utf-8'))


def names_valid(names):
    ordered = sorted(names, key=functools.cmp_to_key(lambda a, b: compare(a, b, True)))
    for i, name in enumerate(ordered):
        relative(name)
        if i:
            previous = ordered[i - 1]
            need(compare(previous, name, True) != 0, 'Windows path collision')
        # A file cannot also be a necessary directory, independent of list order.
        for parent in Path(name).parents:
            if str(parent) == '.':
                continue
            need(not any(compare(parent.as_posix(), f, True) == 0 for f in names), 'File/directory collision')


def inventory(root, expected):
    directories = {str(p).replace('\\', '/') for n in expected for p in Path(n).parents if str(p) != '.'}
    files, dirs = set(), set()
    pending = [root]
    while pending:
        for p in pending.pop().iterdir():
            stat = p.lstat()
            need(not stat.st_file_attributes & 0x400, 'Reparse point in inventory')
            name = p.relative_to(root).as_posix()
            if p.is_dir():
                dirs.add(name)
                pending.append(p)
            else:
                need(p.is_file(), 'Nonordinary inventory entry')
                files.add(name)
    need(files == set(expected) and dirs == directories, 'Component inventory differs')


def readonly_files(manifest):
    ui = manifest['component'] == 'ui'
    contract = manifest['required_contract' if ui else 'contract']
    visual = contract['profile'] == VISUAL_PROFILE
    selected = []
    for f in manifest['files']:
        first = f['path'].split('/')[0]
        shared = compare(first, 'ui-readonly', True) == 0
        panel = any(compare(first, p, True) == 0 for p in ('panel-native', 'panel-mini'))
        exact_panel = f['path'].startswith(('panel-native/', 'panel-mini/'))
        need((exact_panel or (visual and shared)) if ui else (not panel and not shared),
             'Component file owner/root differs')
        if ui and visual and any(compare(f['path'].split('/')[-1], p.split('/')[-1], True) == 0 for p in READONLY_LEAVES):
            need(shared, 'Readonly native leaves cannot be duplicated under a panel root')
        if shared:
            need(f['path'] in READONLY_LEAVES and
                 (f['bytes'], f['sha256'], f['role']) == READONLY_LEAVES[f['path']],
                 'Readonly root must contain only exact pinned native/resource leaves')
            selected.append(f['path'])
    if ui and visual:
        need(len(selected) == 3 and set(selected) == set(READONLY_LEAVES),
             'Readonly three-leaf input is incomplete or duplicated')


def component(path, size, sha, owner, candidate_only):
    anchor = {'path': str(path), 'bytes': size, 'sha256': sha}
    notice = keys(json_value(checked_bytes(path, anchor, LIMIT)), NOTICE_KEYS)
    need(notice['format_version'] == 1 and type(notice['format_version']) is int
         and notice['requirement'] == 'RC-113-P1' and notice['kind'] == 'runtime-component-release'
         and notice['component'] == owner, 'Wrong component notification')
    need(type(notice['eligibleForComposition']) is bool
         and notice['eligibleForComposition'] is (not candidate_only), 'Notification is not admitted in this explicit mode')
    for key in ('p1Passed', 'implementationComplete', 'productComplete'):
        need(notice[key] is False, 'Unexpected global completion flag')
    need(type(notice['limitations']) is list and all(type(s) is str for s in notice['limitations']), 'Invalid limitations')
    root, proof = ordinary(notice['source_root'], True), ordinary(notice['proof_root'], True)
    need(not root.is_relative_to(proof) and not proof.is_relative_to(root), 'Runtime/proof roots overlap')
    m_anchor = keys(notice['manifest'], ('path', 'bytes', 'sha256'))
    need(m_anchor['path'] == ('core-manifest.json' if owner == 'core' else 'ui-payload-manifest.json'), 'Wrong manifest name')
    raw = checked_bytes(root / m_anchor['path'], m_anchor, LIMIT)
    manifest = json_value(raw)
    fields = ['format_version', 'component', 'input_id', 'public_version', 'internal_version', 'build', 'files']
    fields += ['contract'] if owner == 'core' else ['variant', 'required_contract', 'frontend_assembly_name', 'roles']
    keys(manifest, fields)
    need(type(manifest['format_version']) is int and manifest['format_version'] == 1
         and manifest['component'] == owner and manifest['input_id'] == notice['input_id'], 'Component identity mismatch')
    for k in ('input_id', 'public_version', 'internal_version'):
        text(manifest[k])
    keys(manifest['contract' if owner == 'core' else 'required_contract'], CONTRACT_KEYS)
    if owner == 'ui':
        keys(manifest['roles'], ('full', 'mini'))
        for role in ('full', 'mini'):
            keys(manifest['roles'][role], ('runtime_kind', 'executable'))
        text(manifest['variant']); text(manifest['frontend_assembly_name'])
    keys(notice['proofs'], PROOFS)
    keys(manifest['build'], [p + '_manifest_sha256' for p in PROOFS])
    for kind, role in zip(PROOFS, PROOF_ROLES):
        p = keys(notice['proofs'][kind], ('path', 'bytes', 'sha256', 'role'))
        need(p['path'] == kind + '-manifest.json' and p['role'] == role
             and manifest['build'][kind + '_manifest_sha256'] == p['sha256'], 'Proof mapping differs')
        proof_raw = checked_bytes(proof / p['path'], {k: p[k] for k in ('path', 'bytes', 'sha256')}, LIMIT)
        need(json_value(proof_raw)['input_id'] == manifest['input_id'], 'Proof input identity differs')
    need(type(manifest['files']) is list, 'Expected files array')
    names = []
    for f in manifest['files']:
        keys(f, ('path', 'bytes', 'sha256', 'role'))
        relative(f['path']); integer(f['bytes']); hash_text(f['sha256']); text(f['role'])
        first = f['path'].split('/')[0]
        need(not any(compare(first, s, True) == 0 for s in RESERVED + STATE), 'Runtime file occupies reserved root')
        names.append(f['path'])
        p = ordinary(root.joinpath(*f['path'].split('/')))
        with p.open('rb') as stream:
            need(os.fstat(stream.fileno()).st_size == f['bytes']
                 and hashlib.file_digest(stream, 'sha256').hexdigest() == f['sha256'], 'Runtime input differs')
    names_valid(names)
    readonly_files(manifest)
    inventory(root, names + [m_anchor['path']])
    need(identity(manifest) == manifest['input_id'], 'Component ID differs')
    return {'notice': notice, 'anchor': anchor, 'manifest': manifest, 'raw': raw, 'root': root}


def validator(path, size, sha):
    anchor = {'path': str(path), 'bytes': size, 'sha256': sha}
    document = json_value(checked_bytes(path, anchor, LIMIT))
    # This is an externally pinned producer record, not a fourth runtime manifest.
    root = ordinary(document['validatorDirectory'], True)
    hashes = keys(document['validatorHashes'], START_FILES)
    records = keys(document['files'], START_FILES)
    inventory(root, START_FILES)
    for name in START_FILES:
        entry = keys(records[name], ('bytes', 'sha256'))
        need(entry['sha256'] == hashes[name], 'Validator anchor disagreement')
        checked_bytes(root / name, {'path': name, **entry})
    return root, document, anchor


def pair_document(core, ui):
    c, u = core['manifest'], ui['manifest']
    need(c['public_version'] == u['public_version'] and c['contract'] == u['required_contract'], 'Components are not paired')
    readonly_files(c)
    readonly_files(u)
    files = []
    components = []
    for owner, item in (('core', core), ('ui', ui)):
        manifest = item['manifest']
        for f in manifest['files']:
            files.append({**f, 'source_component': owner, 'source_path': f['path']})
        m = item['notice']['manifest']
        components.append({'component': owner, **m, 'input_id': manifest['input_id']})
        files.append({**m, 'role': 'component-manifest', 'source_component': owner, 'source_path': m['path']})
    names_valid([f['path'] for f in files])
    files.sort(key=lambda f: f['path'].encode('utf-16-be'))
    pair = {'format_version': 1, 'component': 'composition', 'input_id': '',
            'public_version': c['public_version'], 'variant': u['variant'],
            'contract': c['contract'], 'components': components, 'files': files}
    lines = ['composition-id-v1', 'public_version|' + c['public_version'], 'variant|' + text(u['variant'])]
    lines += ['contract.' + k + '|' + str(c['contract'][k]) for k in CONTRACT_KEYS]
    lines += ['components']
    lines += ['|'.join((p['component'], p['path'], str(p['bytes']), p['sha256'], p['input_id'])) for p in components]
    lines += ['files']
    lines += ['|'.join((f['path'], str(f['bytes']), f['sha256'], f['role'], f['source_component'], f['source_path'])) for f in files]
    basis = ('\n'.join(lines) + '\n').encode('utf-8')
    pair['input_id'] = 'pair-v1-' + digest(basis)
    return pair, basis


def inspect_with_start(directory, validator_root, expected_pair, expected_profile):
    # Called only by an explicit packaging-tool invocation. It cannot open the
    # product: this exact two-argument mode bypasses maintenance and UI paths.
    need(type(expected_profile) is str and len(expected_profile) > 0, 'Expected contract profile missing')
    run = subprocess.run([str(validator_root / 'OpenRevo.Start.exe'),
                          '--inspect-resident-payload', str(directory)],
                         check=False, capture_output=True, text=True, encoding='utf-8')
    need(run.returncode == 0, 'Independent layout inspector rejected: ' + run.stderr)
    result = json.loads(run.stdout)
    need(result['profile'] == expected_profile and result['staticVerified'] is True
         and result['runtimeVerified'] is False and result['composition_input_id'] == expected_pair, 'Unexpected inspector response')
    return result


def compose(core, ui, output_parent, evidence_parent, validator_root, validator_document,
            candidate_only, inspect=inspect_with_start):
    pair, basis = pair_document(core, ui)
    parent, evidence = ordinary(output_parent, True), ordinary(evidence_parent, True)
    roots = [core['root'], ui['root'], Path(core['notice']['proof_root']), Path(ui['notice']['proof_root']), validator_root]
    for p in (parent, evidence):
        need(not any(p.is_relative_to(q) or q.is_relative_to(p) for q in roots), 'Output and input roots overlap')
    need(not parent.is_relative_to(evidence) and not evidence.is_relative_to(parent), 'Runtime/evidence output roots overlap')
    final, receipt = parent / pair['input_id'], evidence / (pair['input_id'] + '.json')
    need(not os.path.lexists(final) and not os.path.lexists(receipt), 'Composition target or receipt already exists')
    # Every external input/target conflict was checked before this first write.
    stage = Path(tempfile.mkdtemp(prefix='.compose-', dir=parent))
    sources = {'core': core, 'ui': ui}
    try:
        for f in pair['files']:
            source = sources[f['source_component']]
            path = ordinary(source['root'].joinpath(*f['source_path'].split('/')))
            target = stage.joinpath(*f['path'].split('/'))
            target.parent.mkdir(parents=True, exist_ok=True)
            with path.open('rb') as src, target.open('xb') as dst:
                shutil.copyfileobj(src, dst)
            with target.open('rb') as stream:
                need(target.stat().st_size == f['bytes'] and hashlib.file_digest(stream, 'sha256').hexdigest() == f['sha256'], 'Copied file identity differs')
        raw = encoded(pair)
        (stage / 'composition-manifest.json').write_bytes(raw)
        inventory(stage, [f['path'] for f in pair['files']] + ['composition-manifest.json'])
        # Recheck all four validator identities immediately before invoking it.
        for name in START_FILES:
            checked_bytes(validator_root / name, {'path': name, **validator_document['files'][name]})
        verified = inspect(stage, validator_root, pair['input_id'], core['manifest']['contract']['profile'])
        record = {'format_version': 1, 'requirement': 'RC-113-P1', 'input_id': pair['input_id'],
                  'candidateOnly': candidate_only, 'eligibleForExecution': False,
                  'sourceNotices': [core['anchor'], ui['anchor']],
                  'composition_manifest': {'path': 'composition-manifest.json', 'bytes': len(raw), 'sha256': digest(raw)},
                  'idBasisSha256': digest(basis), 'destination': str(final), 'inspector': verified,
                  'p1Passed': False, 'implementationComplete': False, 'productComplete': False}
        # Windows rename refuses an existing destination. Never merge into it.
        os.rename(stage, final)
        with receipt.open('xb') as out:
            out.write(encoded(record))
        return record
    except Exception as error:
        # Retain our new stage/final as failure evidence. No recursive cleanup or
        # rollback touches source components, installed roots or mutable data.
        raise RuntimeError('Composition failed; retained owned stage/final at ' + str(stage) + ' / ' + str(final) + ': ' + str(error)) from error


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('core', 'ui', 'validator'):
        parser.add_argument('--' + name + '-notice', required=True)
        parser.add_argument('--' + name + '-bytes', required=True, type=int)
        parser.add_argument('--' + name + '-sha256', required=True)
    parser.add_argument('--output-parent', required=True)
    parser.add_argument('--evidence-parent', required=True)
    parser.add_argument('--candidate-only', action='store_true', help='Require false candidate notifications; never enables execution')
    args = parser.parse_args()
    core = component(args.core_notice, args.core_bytes, args.core_sha256, 'core', args.candidate_only)
    ui = component(args.ui_notice, args.ui_bytes, args.ui_sha256, 'ui', args.candidate_only)
    vroot, vdoc, _ = validator(args.validator_notice, args.validator_bytes, args.validator_sha256)
    result = compose(core, ui, args.output_parent, args.evidence_parent, vroot, vdoc, args.candidate_only)
    print(json.dumps(result, ensure_ascii=False, allow_nan=False))


if __name__ == '__main__':
    main()
