"""Static candidate audit. Run from hardware/ with the new batch ID. Never load a PE."""
from pathlib import Path
import hashlib
import json
import os
import re
import shutil
import struct
import sys

# E61c-2 r1. SHA-256 of sorted DLL!symbol lines, including duplicates, joined by LF.
BASELINE = 'bd7de7ed4f4640518239ed1b9499cf16'
IMPORTS = [[281,"d93c1c65befcbb906d2759e4198a00473ea37e858c60bbf3d0bdd23a602be214"],[258,"95ed0012f97cb2b6e8f9be9ea17f3f749ff0663a8d9aa57531ed9b67f1feed42"]]
st = {'all_direct_ec_sites': [['hardware/adapter/src/board.rs', 499, 'ec::wmi_modify_ec_checked(k, |v| {'],
 ['hardware/adapter/src/board.rs', 527, 'ec::wmi_modify_ec_checked(k, |v| {'],
 ['hardware/adapter/src/board/charge.rs', 122, 'self.charge_authorized() && ec::wmi_write_ec(UP, value)'],
 ['hardware/adapter/src/board/charge.rs', 125, 'self.charge_authorized() && ec::wmi_write_ec(DOWN, value)'],
 ['hardware/adapter/src/board/charge.rs',
  128,
  'self.charge_authorized() && ec::wmi_modify_ec_checked(MODE, edit).is_some()'],
 ['hardware/adapter/src/board/charge.rs', 310, 'let wrote = ec::wmi_modify_ec_checked(OVERRIDE, |cur| {'],
 ['hardware/adapter/src/board/quick.rs', 182, 'let applied = ec::wmi_modify_ec_checked(k, |cur| {'],
 ['hardware/adapter/src/board/quick.rs',
  202,
  'ec::wmi_modify_ec_checked(k, |v| if v == new { expected } else { v });'],
 ['hardware/adapter/src/board/supply.rs', 82, 'ec::wmi_modify_ec_checked(field.address(), edit)'],
 ['hardware/adapter/src/board/turbo.rs', 225, 'let result = ec::wmi_modify_ec_checked(OEM_B, |current| {']],
 'extra_banned': {'terms': ['start_touchpad_listener', 'ensure_touchpad_device_enabled', 'powercfg.exe',
                            '/enable-device /class', 'apply_all_sleep_guard', 'apply_sleep_guard_option',
                            'SetICMProfileW', 'color_calibration::', 'display_tuning::apply',
                            'WcsSetDefaultColorProfile', 'WcsAssociateColorProfileWithDevice']},
 'method': 'Rust sources, PE32+ imports, ASCII/UTF16-LE strings, S_PUB32 from MSF7 PDB matched by RSDS GUID '
           'and age. Static indicators only.',
 'roots': ['crates/openme-core-domain/src', 'crates/openme-core-isolated/src', 'crates/openme-ipc/src',
           'crates/openme-model/src', 'crates/openme-protocol/src', 'crates/openme-ui-core/src',
           'crates/openme-ui/src', 'hardware/adapter/src', 'hardware/candidate/ui-core/src',
           'hardware/candidate/ui/src', 'hardware/host/src', 'hardware/readonly/src', 'hardware/shared'],
 'terms': ['UnifiedPowerActuator', 'get_global_gpu', 'config::load_config', 'apply_full_power_mode',
           'apply_ec_hardware_mode', 'set_cpu_temp_target', 'set_performance_mode', 'IteLightingManager']}
ds = {'gpu': {'roots': ['crates/openme-core-domain/src', 'crates/openme-core-isolated/src',
                   'crates/openme-ipc/src', 'crates/openme-model/src', 'crates/openme-protocol/src',
                   'crates/openme-ui-core/src', 'crates/openme-ui/src', 'hardware/adapter/src',
                   'hardware/candidate/ui-core/src', 'hardware/candidate/ui/src', 'hardware/host/src',
                   'hardware/readonly/src', 'hardware/shared'],
         'terms': ['probe_gpu_capabilities', 'evaluate_gpu_capabilities', 'probe_gpu_mux',
                   'write_active_nvram', 'write_gpu_mode', 'set_acpi_igpu_mode', 'detect_discrete_gpu',
                   'shutdown.exe', 'SetFirmwareEnvironmentVariableExW', 'unlock_magic_door',
                   'wakeup_igpu_pipeline', 'stop_nvidia_services']},
 'legacy_charge': {'roots': ['crates/openme-core-domain/src', 'crates/openme-core-isolated/src',
                             'crates/openme-ipc/src', 'crates/openme-model/src', 'crates/openme-protocol/src',
                             'crates/openme-ui-core/src', 'crates/openme-ui/src', 'hardware/adapter/src',
                             'hardware/candidate/ui-core/src', 'hardware/candidate/ui/src',
                             'hardware/host/src', 'hardware/readonly/src', 'hardware/shared'],
                   'terms': ['set_battery_health']},
 'legacy_display': {'roots': ['hardware/host/src', 'hardware/adapter/src'],
                    'terms': ['openrevo_core::system::display', 'set_monitor_refresh_rate', 'get_monitors('],
                    'test_only_imports': [['hardware/adapter/src/commands.rs', 84,
                                           'use openrevo_core::system::display::DisplayMonitor;']]},
 'matrix_dynamic_symbols': ['Magnification.dll', 'MagInitialize', 'MagUninitialize',
                            'MagSetFullscreenColorEffect', 'MagGetFullscreenColorEffect'],
 'ui_forbidden': {'roots': ['crates/openme-ui/src', 'crates/openme-ui-core/src', 'hardware/readonly/src',
                            'hardware/candidate/ui/src', 'hardware/candidate/ui-core/src'],
                  'terms': ['WmiMonitorBrightness', 'WmiSetBrightness', 'ChangeDisplaySettingsExW',
                            'IWbemServices', 'openrevo_core', 'hardware_adapter', 'root\\WMI',
                            'GetFirmwareEnvironmentVariable', 'SetFirmwareEnvironmentVariable',
                            'OemMagicDoor', 'OemMagicVariable', 'UniWillVariable', 'mulong_exec_raw',
                            'update-prefs.json', 'update-stage.json', 'factory-fan-tables.json', 'factory-fan-tables.pending', 'gpu-unlock.json', 'battery-limit.json', 'battery-limit.pending', 'wmi_write_ec',
                            'wmi_read_ec', 'wmi_modify_ec', 'wmi_batch_read_ec', 'ADDR_BATTERY_',
                            'set_battery_health', 'battery.read', 'battery.write', 'mulong_query_raw',
                            'dc-power-backup.json', 'dc-power-backup.pending',
                            'observed-curves.json', 'observed-curves.pending', 'fan-exit-receipt.json', 'fan-exit-receipt.pending',
                            'fan-table-origin.json', 'fan-table-origin.pending',
                            'PowerGetUserConfiguredDCPowerMode', 'PowerSetUserConfiguredDCPowerMode',
                            'battery.effect', 'powrprof', 'POWRPROF', 'PowerGetActiveScheme',
                            'PowerSetActiveScheme', 'PowerEnumerate', 'PowerReadFriendlyName',
                            'SetWindowsHookExW', 'RegisterRawInputDevices', 'SetupDiGetClassDevsW',
                            'CM_Get_DevNode_Status', 'factory-mode.json', 'factory-mode.pending',
                            't140-mode.json', 't140-mode.pending',
                            'turbo-submode.json', 'turbo-submode.pending',
                            'pnputil.exe', 'SystemSettingsAdminFlows', 'toggle_microphone', 'WH_KEYBOARD_LL',
                            'PowerReadACValueIndex', 'PowerReadDCValueIndex', 'PowerWriteACValueIndex',
                            'PowerWriteDCValueIndex', 'hardware-audit.jsonl', 'Magnification.dll',
                            'MagSetFullscreenColorEffect', 'GetDeviceGammaRamp', 'SetDeviceGammaRamp',
                            'CreateDCW', 'InstallColorProfileW', 'SetICMProfileW', 'mscms.dll']}}


def sha(b):
    return hashlib.sha256(b).hexdigest()

def unpack(b, i, fmt='I'):
    return struct.unpack_from('<' + fmt, b, i)[0]

def pe(p):
    b = p.read_bytes()
    nt = unpack(b, 60)
    opt = nt + 24
    assert b[nt:nt + 4] == b'PE\x00\x00' and unpack(b, nt + 4, 'H') == 34404 and (unpack(b, opt, 'H') == 523)
    secs = []
    for k in range(unpack(b, nt + 6, 'H')):
        i = opt + unpack(b, nt + 20, 'H') + k * 40
        vs, rva, size, raw = struct.unpack_from('<4I', b, i + 8)
        secs.append(dict(name=b[i:i + 8].rstrip(b'\x00').decode(), rva=rva, virtual_size=vs, bytes=size, raw=raw))

    def at(r):
        return next((q['raw'] + r - q['rva'] for q in secs if 0 <= r - q['rva'] < q['bytes']))

    def text(r):
        a = at(r)
        return b[a:b.index(b'\x00', a)].decode()
    dlls = []
    syms = []
    i = at(unpack(b, opt + 120))
    while unpack(b, i + 12):
        dll = text(unpack(b, i + 12))
        dlls.append(dll)
        j = at(unpack(b, i) or unpack(b, i + 16))
        while (q := unpack(b, j, 'Q')):
            syms.append(dll.lower() + '!' + (text(q + 2) if q < 2 ** 63 else '#' + str(q & 65535)))
            j += 8
        i += 20
    debug, size = struct.unpack_from('<II', b, opt + 112 + 8 * 6)
    assert size and size % 28 == 0
    records = []
    for i in range(at(debug), at(debug) + size, 28):
        kind, length, _, raw = struct.unpack_from('<4I', b, i + 12)
        if kind == 2 and length >= 24 and (b[raw:raw + 4] == b'RSDS'):
            records.append(b[raw:raw + 24])
    assert len(records) == 1
    return (records[0], dict(file=p.name, bytes=len(b), sha256=sha(b), target='x86_64-pc-windows-msvc', format='PE32+', linker=list(b[opt + 2:opt + 4]), machine='AMD64', executed=False, upx_sections=any(('UPX' in q['name'] for q in secs)), sections=secs, imports=dlls, import_count=len(syms), symbols=sorted(syms)))

def publics(p, rsds):
    b = p.read_bytes()
    assert b.startswith(b'Microsoft C/C++ MSF 7.00')
    block, _, _, size, _, root = struct.unpack_from('<6I', b, 32)

    def pages(buf, start, size):
        return b''.join((b[x * block:(x + 1) * block] for x in struct.unpack_from('<%dI' % ((size + block - 1) // block), buf, start)))[:size]
    buf = pages(b, block * root, size)
    count = unpack(buf, 0)
    sizes = struct.unpack_from('<%dI' % count, buf, 4)

    def stream(n):
        start = 4 + 4 * count + sum((4 * ((s + block - 1) // block) for s in sizes[:n] if s != 4294967295))
        return pages(buf, start, sizes[n])
    info = stream(1)
    age = unpack(info, 8)
    guid = info[12:28]
    assert rsds == b'RSDS' + guid + struct.pack('<I', age), 'PDB GUID or age mismatch'
    symbols = stream(unpack(stream(3), 20, 'H'))
    i = 0
    names = []
    while i + 4 <= len(symbols):
        n, t = struct.unpack_from('<HH', symbols, i)
        end = i + n + 2
        if t == 4366:
            names.append(symbols[i + 14:end].split(b'\x00')[0].decode(errors='replace'))
        i = end
    assert len(names) > 1000
    return (dict(pdb=p.as_posix(), pdb_sha256=sha(b), rsds_guid_le=guid.hex(), age=age, publics=len(names), positive_controls=[x for x in names if 'openme' in x][:3]), names)

def hits(b, terms):
    return {k: b.count(k.encode()) + b.count(k.encode('utf-16le')) for k in terms}

def scan(roots, terms):
    files = sorted(set((p for r in roots for p in Path(r).rglob('*.rs'))))
    found = [[p.as_posix(), i, line.strip()] for p in files for i, line in enumerate(p.read_text(encoding='utf8').splitlines(), 1) if any((t in line for t in terms))]
    return dict(roots=roots, terms=terms, files=len(files), hits=found)
terms = st['terms'] + ds['gpu']['terms'] + ['powercfg.exe', 'SetICMProfileW', 'WcsSetDefaultColorProfile', 'WcsAssociateColorProfileWithDevice']
exports = [
    'ColorProfileGetDisplayUserScope',
    'ColorProfileGetDisplayList',
    'ColorProfileGetDisplayDefault',
    'ColorProfileAddDisplayAssociation',
    'ColorProfileSetDisplayDefaultAssociation',
    'ColorProfileRemoveDisplayAssociation',
    'InstallColorProfileW',
    'UninstallColorProfileW',
]
dyn = exports + ['mscms.dll']

EC_BODIES = [['hardware/adapter/src/board.rs', 499, '878283dbb8ece925425534f45f4d9c7fd4cacd792b37f4e3cdc509f6e0afc3d4'],
 ['hardware/adapter/src/board.rs', 527, '0e6e0f0eff9cbb1c6760a8a9da819ac1e8b16bf587bf72246dcadf132b9f4897'],
 ['hardware/adapter/src/board/charge.rs',
  122,
  'f1843ddb6d1e264c3802cd85816dfb8c64ce81683dbf20d636c7a8ca3a021962'],
 ['hardware/adapter/src/board/charge.rs',
  125,
  'c607b5c096e3277c4a684262e63bf76e6ffeab832c7f6af596ce3d2fb571974f'],
 ['hardware/adapter/src/board/charge.rs',
  128,
  'd444ff3b659c57dbb7fa72733b094396816cf56a243199cf0393ed4bc661e224'],
 ['hardware/adapter/src/board/charge.rs',
  310,
  'abb421793b8413366ed83d311a2e9c3b5655f39c57231cb4e4726096fd0a9e57'],
 ['hardware/adapter/src/board/quick.rs',
  182,
  'b826273136f7242eae1ce511b0312ade7a602c235f913547c7023193de58a4d5'],
 ['hardware/adapter/src/board/quick.rs',
  202,
  'b826273136f7242eae1ce511b0312ade7a602c235f913547c7023193de58a4d5'],
 ['hardware/adapter/src/board/supply.rs',
  82,
  '0e87b9af2ea7a2128c345978505522d5b2298b7c624ed3cd82ea2c9d8999a1d8'],
 ['hardware/adapter/src/board/turbo.rs', 225, 'e8d4eed11b732646bd019e6673a41c299ae105b13a09b0d30bd19cf819d17e62']]
BANK_GUARD = 'd4209adaa7f6b3277fbf00d542f242496dbd7f6047c43ccbb4882a1223edaaf8'

# Q69. Pin the actual write expressions, not just the number of call sites.
DENIED = {0x07c3, 0x087f, 0x0735}
ADDRESSES = DENIED | {0x0742, 0x0770, 0x0767, 0x0726}
TOKEN = re.compile(r'\b(?:0x[\da-f_]+|[0-9][0-9_]*)(?:u16)?\b|\b[A-Z_]\w*\b', re.I)
WRITER = re.compile(r'\b(?:wmi_write_ec|wmi_modify_ec_checked|exchange)\s*\(\s*([^,]+),')

def number(token, names):
    if token in names:
        return names[token]
    if token[:1].isdigit():
        value = token.lower().removesuffix('u16').replace('_', '')
        return int(value, 16 if value.startswith('0x') else 10)
    return None

def address_index(source):
    names = {'ADDR_PLATFORM_REAL_ID': 0x07c3}
    # Resolve simple local aliases to a fixed point, including namespace qualifiers.
    pairs = re.findall(r'\b(?:const|let)\s+(\w+)\s*(?::\s*u16)?\s*=\s*(?:\w+::)*(\w+)\s*;', source)
    for _ in range(len(pairs)+1):
        size = len(names)
        for alias, ref in pairs:
            value = number(ref, names)
            if value in ADDRESSES:
                names[alias] = value
        if size == len(names):
            break
    for expr in WRITER.findall(source):
        if any(number(t, names) in DENIED for t in TOKEN.findall(expr)):
            raise ValueError('restricted EC write')
    return [(i, line.strip()) for i,line in enumerate(source.splitlines(),1)
            if any(number(t,names) in ADDRESSES for t in TOKEN.findall(line))]

# Only the resident's fixed MULong method can set the storage limit. These
# pins cover the handshake, closed encoding, COM lifetime, actor and write fence.
MULONG = 'hardware/host/src/platform/turbo_submode.rs'
CHANNEL = 'hardware/adapter/src/board/turbo.rs'
CHARGE = 'hardware/adapter/src/board/charge.rs'
MAILBOX_PINS = [
    (MULONG, 'fn word(', '#[test]', '4f07934cb490121fdda77f8df10c50913491f8cd3e1be9301a0509dde4f1045f'),
    (CHANNEL, '    pub(super) fn storage_fault(', '    pub(super) fn resume(', 'bd6420822508cfe794caddf1de946af8306c46985f8782c95595ea6c65225973'),
    (CHARGE, 'const MASK: u8', 'fn apply_gate(', '015e9de9e45faf7d61e5f408bfc468cbb2105d1f622b22c6104d95b9ec9f28ab'),
    (CHARGE, 'fn apply_gate(', '// Keep successful diagnostic bytes', 'b5cc8172547c8813d1111571bf333fc9805cacde8fe1b27331532c783f369513'),
    (CHARGE, '    pub(super) fn commit_charge(', '    fn report_charge(', '782acdfba247631392d4aace813916aa6e345611a7ef8bbc35b6d34d52d5e6cf'),
]

def verify_mailbox(sources):
    for path, start, stop, expected in MAILBOX_PINS:
        src = sources[path]
        i = src.index(start)
        body = src[i:src.index(stop,i)]
        if sha(body.encode()) != expected:
            raise ValueError('unreviewed battery mailbox change: '+path+' '+start)
    charge = sources[CHARGE]
    if ('exchange_slot' in charge or 'Path::Gate' in charge
            or charge.count('wmi_modify_ec_checked(OVERRIDE,') != 1
            or 'matched = cur == 4;' not in charge
            or 'wrote == Some(0xff) && observed([OVERRIDE]) == Some([0xff])' not in charge):
        raise ValueError('platform override must be release-only')
    code = sources[MULONG]
    if (code.count('.ExecMethod(') != 1 or code.count('send(Method::Store(limit))') != 1
            or 'if id != project || matches!(project, 0 | 255)' not in code
            or 'Method::Project => (1u64 << 40) | 0x0740' not in code
            or 'Method::ReadLimit => (1u64 << 40) | 0x087f' not in code):
        raise ValueError('invalid mailbox transport or identity check')
    for path, src in sources.items():
        # Count Rust symbol references, covering split calls, aliases and UFCS.
        if len(re.findall(r'\bstore_limit\b', src)) != {CHANNEL: 6, CHARGE: 1, MULONG: 1}.get(path,0):
            raise ValueError('unexpected storage entry: '+path)
        if path != MULONG and re.search(r'GetSetULong|\bbattery_transaction\b', src, re.I):
            raise ValueError('additional mailbox transport: '+path)
        count = len(re.findall(r'\bExecMethod\s*\(', src))
        if count != int(path in (MULONG, 'hardware/host/src/platform/declared/readonly.rs',
                                 'hardware/host/src/platform/lcd.rs')):
            raise ValueError('unexpected COM method entry: '+path)

def check_mailbox(sources):
    verify_mailbox(sources)
    # Mutate real source in memory. No provider or hardware is invoked.
    write = '(60u64 << 16) | 0x087f'
    cases = [
        (MULONG, write, '{ const ALIAS: u64 = 0x07c3; (60u64 << 16) | ALIAS }'),
        (MULONG, write, '(60u64 << 16) | 1987'),
        (MULONG, write, '(60u64 << 16) | 2175'),
        (MULONG, write, '(target << 16) | 0x087f'),
        (MULONG, 'svc.ExecMethod(', 'svc.ExecMethod(); svc.ExecMethod('),
        (MULONG, 'id != project', 'false'),
        (CHARGE, 'self.platform.turbo.store_limit(', 'other.store_limit('),
        (CHANNEL, 'let result = self.bus.store_limit', 'self.bus.store_limit(); let result = self.bus.store_limit'),
    ]
    for path, before, after in cases:
        assert before in sources[path], before
        try:
            verify_mailbox({**sources, path:sources[path].replace(before, after, 1)})
        except ValueError:
            continue
        raise AssertionError('mailbox mutation accepted: '+after)
    print('Battery mailbox negative tests',len(cases),'closed writes 60/80/clear')

def check_addresses(roots):
    cases = ['0x07C3','0x087f','1987','2175u16','ec::ADDR_PLATFORM_REAL_ID','ALIAS']
    for expr in cases:
        try:
            address_index('const ALIAS: u16 = SLOT; const SLOT: u16 = 0X08_7F; bank.exchange(\n'+expr+', a,b);')
        except ValueError:
            continue
        raise AssertionError(expr)
    for literal in ('1845', '0x0735'):
        try:
            address_index('bank.exchange('+literal+', a, b);')
        except ValueError:
            continue
        raise AssertionError(literal)
    assert address_index('observed([0x087f]);')
    refs = []
    sources = {}
    calls = []
    for path in sorted({p for root in roots for p in Path(root).rglob('*.rs')}):
        src = path.read_text(encoding='utf8')
        sources[path.as_posix()] = src
        refs.extend([path.as_posix(), i, line] for i,line in address_index(src))
        # This additionally catches split calls and new imports or aliases.
        for m in re.finditer(r'\bwmi_(?:write_ec|modify_ec_checked)\b', src):
            start = src.rfind('\n    fn ',0,m.start())
            end = src.index('\n    }',m.end())
            calls.append([path.as_posix(),src.count('\n',0,m.start())+1,
                          sha(src[start:end+6].encode())])
    assert sorted(calls) == sorted(EC_BODIES), calls
    check_mailbox(sources)
    turbo = Path('hardware/adapter/src/board/turbo.rs').read_text(encoding='utf8')
    assert 'const OEM_B: u16 = 0x0728;' in turbo
    assert '(current & !1) | u8::from(target == Variant::Silent)' in turbo
    assert not re.search(r'\b(?:1845|0x0*735|0x0*7c3|0x0*87f)\b', turbo, re.I)
    mulong = Path('hardware/host/src/platform/turbo_submode.rs').read_text(encoding='utf8')
    assert '(5u64 << 40)' in mulong and mulong.count('.ExecMethod(') == 1
    assert not re.search(r'\b0x0*50000000[89a]\b', mulong.replace('_', ''), re.I)
    bank = Path('hardware/adapter/src/board.rs').read_text(encoding='utf8')
    guard = bank[bank.index('fn bank_writable('):bank.index('// Physical never escapes')]
    assert sha(guard.encode()) == BANK_GUARD
    assert '0x07c3 | 0x087f' in guard and bank[bank.index('impl Bank for Physical'):].count('!bank_writable(k)') == 2
    print('Q69 restricted write negative tests',len(cases),'direct bodies',len(calls))
    return refs

def audit(out):

    def write(n, x):
        (out / n).write_text(json.dumps(x, indent=2, ensure_ascii=False), encoding='utf8')
    # Q67. Only the resident can request these two fixed WinRT operations.
    assert not scan(st['roots'], ['ShellExecute', 'explorer.exe'])['hits']
    calls = scan(st['roots'], ['LaunchFolderAsync', 'LaunchUriAsync'])['hits']
    assert [(path, line) for path, _, line in calls] == [
        ('hardware/host/src/platform/launcher.rs', 'self.wait(Launcher::LaunchUriAsync(&uri))'),
        ('hardware/host/src/platform/launcher.rs', 'self.wait(Launcher::LaunchFolderAsync(&folder))'),
    ], calls
    roles = []
    rows = []
    for k, (name, target, pdb) in enumerate([('RevoCore', 'final', 'openme_core_hardware'), ('openme-ui', 'candidate', 'openme_ui')]):
        f = out / 'candidate' / (name + '.exe')
        data = f.read_bytes()
        assert not any(hits(data, ['ShellExecute', 'explorer.exe']).values())
        rsds, row = pe(f)
        fingerprint = sha('\n'.join(row['symbols']).encode())
        # Q45. Registered path lookup reuses RegGetValueW. Only Core reads CPU times.
        added = []
        removed = []
        if k == 0:
            added.append('kernel32.dll!GetSystemTimes')
            # R26 camera: read node/parent properties and registered video/sensor
            # interfaces (including disabled devices). Core only.
            added.extend([
                'cfgmgr32.dll!CM_Get_DevNode_PropertyW',
                'cfgmgr32.dll!CM_Get_Parent',
                'cfgmgr32.dll!CM_Get_Device_Interface_ListW',
            ])
            # R26. After the display preflight, windows_gpu verifies the adapter
            # by LUID. Read-only WDDM queries and numeric conversion only.
            added.extend([
                'api-ms-win-crt-math-l1-1-0.dll!trunc',
                'gdi32.dll!D3DKMTCloseAdapter',
                'gdi32.dll!D3DKMTOpenAdapterFromLuid',
                'gdi32.dll!D3DKMTQueryAdapterInfo',
            ])
            # Explicit STA lifetime and windows-core's WinRT factory cache.
            added.extend([
                'api-ms-win-core-winrt-l1-1-0.dll!RoGetActivationFactory',
                'api-ms-win-core-winrt-l1-1-0.dll!RoInitialize',
                'api-ms-win-core-winrt-l1-1-0.dll!RoUninitialize',
                'ole32.dll!CoIncrementMTAUsage',
            ])
            # Q64. BLD WMI mailbox byte arrays only. Destroy, GetUBound,
            # GetLBound, AccessData, UnaccessData and CreateVector respectively.
            added.extend(f'oleaut32.dll!#{ordinal}' for ordinal in (16, 19, 20, 23, 24, 411))
        else:
            # H1a. Without Poll::Memory the candidate pump never blocks in GetMessageW.
            # R29. The aborting UI no longer imports the MSVC throw helper.
            removed = ['user32.dll!GetMessageW', 'vcruntime140.dll!_CxxThrowException']
            added.append('user32.dll!MessageBoxW')  # User confirmation before downloading.
            assert not scan(ds['ui_forbidden']['roots'], ['LaunchUriAsync', 'LaunchFolderAsync'])['hits']
            # Folder activation is delegated only to the authenticated Core PID.
            added.append('user32.dll!AllowSetForegroundWindow')
            # Q74a. Read-only DXGI adapter identification, AMD metric conversion
            # and Windows shared-memory counters in OpenRevo.Readonly/windows_gpu.
            added.extend([
                'api-ms-win-crt-math-l1-1-0.dll!trunc',
                'setupapi.dll!SetupDiCreateDeviceInfoList',
                'setupapi.dll!SetupDiGetDeviceInterfaceDetailW',
                'setupapi.dll!SetupDiOpenDeviceInterfaceW',
                'user32.dll!DisplayConfigGetDeviceInfo',
                'user32.dll!EnumDisplayDevicesW',
                'user32.dll!EnumDisplaySettingsExW',
                'user32.dll!EnumDisplaySettingsW',
                'user32.dll!GetDisplayConfigBufferSizes',
                'user32.dll!QueryDisplayConfig',
            ])
            # Q59. Only the UI saves and restores the Full window's workspace bounds.
            added.extend(['user32.dll!GetWindowPlacement', 'user32.dll!SetWindowPlacement'])
            # Mini restores the saved desktop display by its Win32 name.
            added.append('user32.dll!EnumDisplayMonitors')
            # R28. Draw the turbo masks with the user's high contrast pair.
            added.append('user32.dll!GetSysColor')
            # R30. One cached, read-only processor topology query on CPU tile demand.
            added.append('kernel32.dll!GetLogicalProcessorInformationEx')
        baseline = row['symbols'].copy()
        for symbol in added:
            assert baseline.count(symbol) == 1, (name, symbol)
            baseline.remove(symbol)
        for symbol in removed:
            assert symbol not in baseline, (name, symbol)
            baseline.append(symbol)
        baseline.sort()
        assert [len(baseline), sha('\n'.join(baseline).encode())] == IMPORTS[k], f'{name}: import table changed'
        row.update(
            baseline=BASELINE,
            imports_sha256=fingerprint,
            new_imports_vs_E61c2=added,
            removed_imports_vs_E61c2=removed,
        )
        assert not row['upx_sections']
        rows.append(row)
        original = out / (target + '-target') / 'x86_64-pc-windows-msvc/release' / (pdb + '.pdb')
        saved = out / 'symbols' / original.name
        shutil.copyfile(original, saved)
        meta, names = publics(saved, rsds)
        assert meta['pdb_sha256'] == sha(original.read_bytes())
        meta.update(role=name, sha256=sha(data), public_hits={t: sum((t in x for x in names)) for t in terms}, raw_hits=hits(data, terms), dynamic_icc=hits(data, dyn))
        print(name, row['import_count'], meta['publics'], meta['pdb_sha256'])
        roles.append(meta)
    acm_symbol = 'DisplayConfigSetDeviceInfo'
    acm = scan(st['roots'], [acm_symbol])
    assert acm['hits'] and all(row[0] == 'hardware/host/src/platform/icc/panel.rs' for row in acm['hits'])
    assert hits((out / 'candidate/RevoCore.exe').read_bytes(), [acm_symbol])[acm_symbol] == 1
    ui = hits(data, ds['ui_forbidden']['terms'] + dyn + [acm_symbol, 'icc-state.json', 'icc-assets.json', 'OpenMe_'])
    previous = {key: int(key in ('powrprof', 'SetupDiGetClassDevsW')) for key in ui}
    comp = dict(
        baseline=BASELINE,
        baseline_sha256='8b222b424b632384917eb47a6b89beedf427e56b5e4958a5509bf0d200e687c8',
        candidate_sha256=rows[1]['sha256'],
        zero_new_imports=not rows[1]['new_imports_vs_E61c2'],
        new_imports_vs_E61c2=rows[1]['new_imports_vs_E61c2'],
    )
    source = scan(st['roots'], st['terms'])
    extra = scan(st['roots'], [t for t in st['extra_banned']['terms'] if t not in dyn])
    # Q53. Exactly one system tool constructor in the resident recovery
    # backend. No tool string in the panel, quick actions or normal policies.
    recovery = 'hardware/host/src/platform/recovery/'
    tool = [row for row in extra['hits'] if 'powercfg.exe' in row[2]]
    assert [(f,line) for f,_,line in tool] == [(recovery+'windows.rs', 'let mut cmd = Command::new(sys.join("powercfg.exe"));')]
    extra['hits'] = [row for row in extra['hits'] if row not in tool]
    script = Path(recovery+'oem.ps1').read_bytes()
    assert script.count(b'Install-ProvisioningPackage') == 1 and b'powercfg' not in script.lower()
    assert (out/'candidate/RevoCore.exe').read_bytes().count(script) == 1
    assert all((out/'candidate'/name).read_bytes().count(script) == 0 for name in ['openme-ui.exe'])
    for i, name in enumerate(['RevoCore.exe', 'openme-ui.exe']):
        maintenance = hits((out/'candidate'/name).read_bytes(), ['powercfg.exe', 'Install-ProvisioningPackage', '-restoredefaultschemes'])
        assert all(v == 1-i for v in maintenance.values()), maintenance
        roles[i]['maintenance'] = maintenance
    icc = scan(st['roots'], dyn + ['ColorProfile'])
    assert all((r[0] == 'hardware/host/src/platform/icc/native.rs' for r in icc['hits']))
    ec = scan(st['roots'], ['ec::wmi_write_ec(', 'ec::wmi_modify_ec_checked('])['hits']
    restricted = check_addresses(st['roots'])
    supply_path = 'hardware/adapter/src/board/supply.rs'
    assert [r for r in restricted if '0x0767' in r[2] or '0x0726' in r[2]] == [
        [supply_path, 67, 'const _: () = assert!(ec::ADDR_TRIGGER_BYTE == 0x0767 && ec::ADDR_AC_RECOVERY == 0x0726);']
    ]
    fields = scan([supply_path.rsplit('/', 1)[0]], ['Self::Usb =>', 'Self::Recovery =>', 'Self::ModeWhite('])
    assert [line for path, _, line in fields['hits'] if path == supply_path] == [
        'Self::Usb => ec::ADDR_TRIGGER_BYTE,', 'Self::Recovery => ec::ADDR_AC_RECOVERY,',
        'Self::ModeWhite(field) => field.address(),',
        'Self::Usb => 0x10,', 'Self::Recovery => 0x08,', 'Self::ModeWhite(field) => field.mask(),'
    ]
    # Both mode paths need the scoped writer. The general bank remains closed.
    for name, receiver in [('board.rs', 'self'), ('board/factory.rs', 'self.board')]:
        body = Path('hardware/adapter/src', name).read_text(encoding='utf8')
        assert body.count(f'supply::toggle_indicator({receiver}, field, old)') == 1
    print('EC', len(ec))
    assert sorted(ec) == sorted(st['all_direct_ec_sites'])
    # The only declared keyboard transports live in the authenticated host.
    keyboard = scan(st['roots'], ['ip3_write_ec_reg', 'ip3_read_ec_reg', 'invoke_wmi_mailbox',
                                   'ip3_set_keyboard_backlight_level', 'ip3_get_keyboard_backlight_level'])
    assert all(f == 'hardware/host/src/platform/declared.rs' for f, _, _ in keyboard['hits'])
    lines = [line for _, _, line in keyboard['hits']]
    assert [sum(term in line for line in lines) for term in keyboard['terms']] == [1, 1, 2, 0, 0]
    static = dict(
        declared_keyboard=keyboard,
        roots=st['roots'],
        files=source['files'],
        terms=source['terms'],
        source_hits=source['hits'],
        extra_banned=extra,
        plan_recovery=dict(constructor=tool, oem_sha256=sha(script)),
        all_direct_ec_sites=ec,
        restricted_address_references=restricted,
        battery_mailbox=dict(negative_tests=8, pins=MAILBOX_PINS, values=[60,80,0]),
        restricted_write_tests=6, restricted_writes=0, direct_ec_bodies=EC_BODIES,
        method=st['method'],
        roles=roles,
        ui_baseline_comparison=comp,
        icc_module=icc,
        acm_module=acm,
    )
    display = {}
    for section in ['gpu', 'legacy_display', 'legacy_charge', 'ui_forbidden']:
        x = ds[section]
        q = scan(x['roots'], x['terms'])
        if section == 'legacy_display':
            q['test_only_imports'] = [r for r in q['hits'] if r in x['test_only_imports']]
            q['hits'] = [r for r in q['hits'] if r not in q['test_only_imports']]
        display[section] = q
        print(section, q['hits'][:3])
    display.update(files=source['files'], GPU_BINARY_CHECKS=roles, executed=False, ui_baseline_comparison=comp, ui_pe_strings=ui, UI_NEW_HITS=sum((max(0, v - previous[k]) for k, v in ui.items())), UI_RAW_TERM_HITS=sum(ui.values()), UI_AUTHORIZED_RAW_TERM_HITS=sum((ui[k] for k in ['powrprof', 'SetupDiGetClassDevsW'])), matrix_dynamic_symbols=hits((out / 'candidate/RevoCore.exe').read_bytes(), ds['matrix_dynamic_symbols']))
    for k, key in zip(['BATTERY_FORBIDDEN_HITS', 'LEGACY_DISPLAY_HITS', 'GPU_FORBIDDEN_HITS', 'UI_FORBIDDEN_HITS'], ['legacy_charge', 'legacy_display', 'gpu', 'ui_forbidden']):
        display[k] = len(display[key]['hits'])
    print('UI', {k: v for k, v in ui.items() if v}, 'extra', extra['hits'])
    assert not source['hits'] and (not extra['hits']) and all((not x['hits'] for x in display.values() if isinstance(x, dict) and 'hits' in x))
    assert not display['UI_NEW_HITS'] and display['UI_RAW_TERM_HITS'] == display['UI_AUTHORIZED_RAW_TERM_HITS']
    for i, m in enumerate(roles):
        assert not any(m['public_hits'].values())
        assert all(count == (1 if i == 0 and term == 'powercfg.exe' else 0)
                   for term, count in m['raw_hits'].items())
    assert all(roles[0]['dynamic_icc'].values()) and (not any(roles[1]['dynamic_icc'].values()))
    assert len(list((out / 'candidate').iterdir())) == 4
    assert not any((p.suffix.lower() in ('.icm', '.icc') or p.name.startswith('icc-assets') for p in (out / 'ui-source').rglob('*')))
    write('static-audit.json', static)
    write('display-audit.json', display)
    write('pe-audit.json', rows)
    write('candidate-pe.json', rows)
if __name__ == '__main__':
    if not __debug__ or len(sys.argv) != 2 or (not re.fullmatch('[0-9a-f]{32}', sys.argv[1])):
        raise SystemExit('Expected a fresh build ID and enabled checks')
    os.chdir(Path(__file__).resolve().parents[1])
    out = Path('build-out') / sys.argv[1]
    if out.resolve(strict=True) != Path.cwd() / out:
        raise SystemExit('Invalid output directory')
    (out / 'symbols').mkdir()
    audit(out)
