"""Independent VisualBoundary1 declarations/codecs from its closed schema.

The old declaration compiler supplies only the unchanged business structures.
No runtime source is linked or executed by generation.
"""
import json

CS_TYPES={'i32':'int','i64':'long','u32':'uint','u64':'ulong','f64':'double','bool':'bool','string':'string'}
RS_TYPES={'i32':'i32','i64':'i64','u32':'u32','u64':'u64','f64':'f64','bool':'bool','string':'String'}

def generate(schema, schema_sha, generator_sha, base_generator, snake):
    cfg=schema['visual_boundary']
    base=dict(schema);base.pop('visual_boundary')
    base_compiler=base_generator(base)
    files=base_compiler.generate(schema_sha,generator_sha)
    # Reuse the existing inline Snapshot rule from the one business schema.
    def snapshot_rule(node):
        if isinstance(node,dict):
            if 'within' in node and node['within']['field']=='Snapshot':return node
            for item in node.values():
                found=snapshot_rule(item)
                if found is not None:return found
        if isinstance(node,list):
            for item in node:
                found=snapshot_rule(item)
                if found is not None:return found
        return None
    snapshot_predicate=snapshot_rule(base_compiler.records['PanelFrame']['valid'])
    if snapshot_predicate is None:raise ValueError('Missing authoritative inline Snapshot predicate')
    enums=cfg['enums'];records=cfg['records']
    controls=cfg['control_variants'];edges=cfg['edge_variants']
    def fieldtype(owner,n):return next(f['type'] for f in records[owner] if f['name']==n)
    def expr(e,owner,lang):
        op,arg=next(iter(e.items()))
        def fld(n):return n if lang=='cs' else 'self.'+snake(n)
        def literal(x):return json.dumps(x) if not isinstance(x,str) else json.dumps(x)
        def value(n):
            v=fld(n)
            if fieldtype(owner,n) in enums:v='(int)'+v if lang=='cs' else v+'.0'
            return v
        if op=='all':return '('+' && '.join(expr(x,owner,lang) for x in arg)+')'
        if op in ['eq','gt','gte']:
            n,v=arg;return '('+value(n)+{'eq':' == ','gt':' > ','gte':' >= '}[op]+literal(v)+')'
        if op=='range':
            n,lo,hi=arg;v=value(n)
            return f'({v} >= {literal(lo)} && {v} <= {literal(hi)})'
        if op=='motionRate':
            if fieldtype(owner,arg)!='f64':raise ValueError('Motion rate requires f64')
            return '('+' || '.join(f'{fld(arg)} == {literal(rate)}' for rate in cfg['motion_rates'].values())+')'
        if op=='valid':return f'({fld(arg)} is not null && {fld(arg)}.Valid)' if lang=='cs' else fld(arg)+'.valid()'
        if op=='defined':return f'Enum.IsDefined({fld(arg)})' if lang=='cs' else fld(arg)+'.is_defined()'
        if op=='rect':
            return '((long)X + Width <= int.MaxValue && (long)Y + Height <= int.MaxValue)' if lang=='cs' else '((self.x as i64)+(self.width as i64)<=i32::MAX as i64 && (self.y as i64)+(self.height as i64)<=i32::MAX as i64)'
        if op=='snapshotValid':return base_compiler.expression(snapshot_predicate,{'Snapshot':{'name':'Snapshot','type':'PanelSnapshot','nullable':False}},lang,'' if lang=='cs' else 'self.')
        if op=='initialEdge':return 'Visual is NoMotionEdge { Valid: true }' if lang=='cs' else 'matches!(&self.visual, VisualEdge::NoMotionEdge(v) if v.valid())'
        if op=='initialGeometry':return 'Geometry.GeometrySeq == 1' if lang=='cs' else 'self.geometry.geometry_seq == 1'
        if op=='abortKind':return '((RenderSequence>0 && RegistrationId>0) || (RenderSequence==0 && (Reason is Reason.WindowLost or Reason.NativeApplyFailure or Reason.ProtocolViolation)))' if lang=='cs' else '((self.render_sequence>0 && self.registration_id>0) || (self.render_sequence==0 && matches!(self.reason.0,7|16|17)))'
        if op=='sameFrequencyDeadline':return 'DeadlineQpc >= QpcStart && Full.ConnectionGeneration != Mini.ConnectionGeneration' if lang=='cs' else 'self.deadline_qpc>=self.qpc_start && self.full.connection_generation!=self.mini.connection_generation'
        if op=='atomic':return 'VisualBoundaryRules.ValidAtomic(this)' if lang=='cs' else 'valid_atomic(self)'
        raise ValueError('Unsupported visualcheck '+op)
    # The finite field/check compiler is shared by both languages; no C# business formulas.
    cs=['// Generated VisualBoundary1; DO NOT EDIT.','#nullable enable','using System;','using System.IO;','using System.Text.Json;','using System.Text.Json.Serialization;','namespace OpenRevo.ResidentProtocol;','']
    rs=['// Generated VisualBoundary1; DO NOT EDIT.','use serde::{Deserialize, Serialize};','use super::panel_models::*;','']
    for name,values in enums.items():
        cs.append('public enum '+name+' { '+', '.join(f'{k} = {v}' for k,v in values.items())+' }')
        rs += ['#[derive(Clone, Copy, Debug, Serialize, Deserialize)]','#[serde(transparent)]',f'pub struct {name}(pub i32);',f'impl {name} {{ pub fn is_defined(self)->bool {{ matches!(self.0, '+ ' | '.join(map(str,values.values()))+') } }']
    cs += ['[JsonConverter(typeof(VisualControlConverter))]','public abstract record VisualControl(int VisualContract,long ConnectionGeneration,long ControlSeq,long Epoch,VisualAction Action,long ObservedQpc) { [JsonIgnore] public abstract bool Valid { get; } }',
           '[JsonConverter(typeof(VisualEdgeConverter))]','public abstract record VisualEdge(VisualMode Mode,long RenderSequence) { [JsonIgnore] public abstract bool Valid { get; } [JsonIgnore] public virtual long? Deadline => null; }']
    for name,fields in records.items():
        params=[];rs_fields=[]
        for f in fields:
            typ=CS_TYPES.get(f['type'],f['type']);rt=RS_TYPES.get(f['type'],f['type'])
            optional=f['optional']
            attr='[property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] ' if optional else ''
            params.append(attr+typ+('?' if optional else '')+' '+f['name']+(' = null' if optional else ''))
            at=f'#[serde(rename="{f["name"]}"'+(', default, skip_serializing_if="Option::is_none"' if optional else '')+')]'
            rs_fields += [at, 'pub '+snake(f['name'])+': '+('Option<'+rt+'>' if optional else rt)+',']
        parent=''
        if name in controls:parent=' : VisualControl(VisualContract,ConnectionGeneration,ControlSeq,Epoch,Action,ObservedQpc)'
        if name in edges:parent=' : VisualEdge(Mode,RenderSequence)'
        override='override ' if parent else ''
        cs += ['public sealed record '+name+'('+', '.join(params)+')'+parent+' {',f'[JsonIgnore] public {override}bool Valid => '+expr(cfg['checks'][name],name,'cs')+';']
        if name in ['BeginEdge','HoldEdge']:cs.append('[JsonIgnore] public override long? Deadline => DeadlineQpc;')
        cs.append('}')
        rust_check=expr(cfg['checks'][name],name,'rs')
        if rust_check.startswith('(') and rust_check.endswith(')'):rust_check=rust_check[1:-1]
        rs += ['#[derive(Clone, Debug, Serialize, Deserialize)]','#[serde(deny_unknown_fields)]','pub struct '+name+' {']+rs_fields+['}',f'impl {name} {{ pub fn valid(&self)->bool {{ '+rust_check+' } }']
    cs += ['public sealed record VisualEnvelope(int Version, VisualControl Visual);',
           'public abstract record PanelIngress;','public sealed record BusinessIngress(PanelRequest Request) : PanelIngress;','public sealed record VisualIngress(VisualControl Control) : PanelIngress;',
           'public abstract record PanelWireFrame;','public sealed record BusinessWireFrame(PanelFrame Frame):PanelWireFrame;','public sealed record AttachedWireFrame(VisualAttached Frame):PanelWireFrame;','public sealed record AtomicWireFrame(PresentationAtomic Frame):PanelWireFrame;','public sealed record ContextWireFrame(PresentationContext Frame):PanelWireFrame;']
    for union,tag,variants in [('VisualControl','Action',controls),('VisualEdge','Mode',edges)]:
        cs += [f'public sealed class {union}Converter : JsonConverter<{union}> {{',f'public override {union} Read(ref Utf8JsonReader reader, Type type, JsonSerializerOptions options) {{ using var d=JsonDocument.ParseValue(ref reader); int tag=d.RootElement.GetProperty("{tag}").GetInt32(); return tag switch {{']
        for n,v in variants.items():cs.append(f'{v} => JsonSerializer.Deserialize(d.RootElement, VisualBoundaryCodec.Context.{n}) ?? throw new JsonException(),')
        cs += ['_ => throw new JsonException("Unknown closed visual tag") }; }',f'public override void Write(Utf8JsonWriter writer,{union} value,JsonSerializerOptions options) {{ switch(value) {{']
        for n in variants:cs.append(f'case {n} x: JsonSerializer.Serialize(writer,x,VisualBoundaryCodec.Context.{n}); break;')
        cs += ['default: throw new JsonException(); } }','}']
        rs += ['#[derive(Clone, Debug, Serialize)]','#[serde(untagged)]',f'pub enum {union} {{']+[f'{n}({n}),' for n in variants]+['}',f"impl<'de> Deserialize<'de> for {union} {{ fn deserialize<D: serde::Deserializer<'de>>(d:D)->Result<Self,D::Error> {{ let v=serde_json::Value::deserialize(d)?; let tag=v.get(\"{tag}\").and_then(|x|x.as_i64()).ok_or_else(||serde::de::Error::custom(\"Missing tag\"))?; match tag {{"]
        rs += [f'{v} => serde_json::from_value(v).map({union}::{n}).map_err(serde::de::Error::custom),' for n,v in variants.items()]
        rs += ['_=>Err(serde::de::Error::custom("Unknown tag")) } } }',f'impl {union} {{ pub fn valid(&self)->bool {{ match self {{']+[f'Self::{n}(x)=>x.valid(),' for n in variants]+['} } }']
    cs += ['[JsonSourceGenerationOptions(GenerationMode=JsonSourceGenerationMode.Metadata)]']
    for n in list(records)+['VisualEnvelope','VisualControl','VisualEdge']:cs.append(f'[JsonSerializable(typeof({n}))]')
    cs += ['internal partial class VisualJsonContext : JsonSerializerContext { }']
    from pathlib import Path
    root=Path(__file__).parent
    cs.append((root/'visual_codec.cs.in').read_text(encoding='utf-8'))
    rs.append((root/'visual_codec.rs.in').read_text(encoding='utf-8'))
    files['csharp/VisualBoundary.g.cs']=('\n'.join(cs)+'\n').encode()
    files['rust/visual_models.rs']=('\n'.join(rs)+'\n').encode()
    identity=files['csharp/TransportIdentity.g.cs'].decode()+'[assembly: AssemblyMetadata("VisualContract", "1")]\n'
    files['csharp/TransportIdentity.g.cs']=identity.encode()
    return files
