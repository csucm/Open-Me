"""Emit authorized pure timeline mirrors and independent IEEE-step golden input.

Expected bits use exact Fraction operations rounded once per AST step, not a
Rust/C# implementation under test. No compilation, fixture execution or product.
"""
from pathlib import Path
from fractions import Fraction
import json,hashlib,struct,argparse,math

ROOT=Path(__file__).resolve().parents[4]
RULE=ROOT/'native/contracts/visual/visual-timeline.rules.json'
SCHEMA=ROOT/'native/contracts/transport/v15_visual_boundary1.schema.json'
REFERENCE=ROOT/('native/contracts/transport/artifacts/'
    'v15-visual-boundary1-a85f2d6d52d2264e7fc666faad9df668585f6046ce62219d23eacf9e699fcf3a/'
    'proof/reference-ui/PanelTransition.cs')
def b64(x):return struct.pack('>d',x).hex()
def op(name,*args):return {name:list(args)}
def var(n):return {'var':n}
def lit(n):return {'literal':n}
def round_op(name,a,b):
    x,y=Fraction.from_float(a),Fraction.from_float(b)
    return float({'add':lambda:x+y,'sub':lambda:x-y,'mul':lambda:x*y,'div':lambda:x/y}[name]())
def expected(node,env):
    k,a=next(iter(node.items()))
    if k=='literal':return float(a)
    if k=='var':return env[a]
    if k=='ticks':return 0.0 if env['timestamp']<=env['start'] else float(env['timestamp']-env['start'])
    if k=='select':return expected(a[1] if env['target_mini'] else a[2],env)
    if k=='clamp':
        v,lo,hi=[expected(x,env) for x in a];return min(hi,max(lo,v))
    if k=='neg':return -expected(a[0],env)
    return round_op(k,expected(a[0],env),expected(a[1],env))
def source(node,lang):
    k,a=next(iter(node.items()))
    if k=='literal':return repr(float(a))
    if k=='var':return a
    if k=='ticks':return '(timestamp <= start ? 0.0 : (double)unchecked((ulong)timestamp-(ulong)start))' if lang=='cs' else '(if timestamp <= start {0.0} else {(timestamp as u64).wrapping_sub(start as u64) as f64})'
    if k=='select':return f'(target_mini ? {source(a[1],lang)} : {source(a[2],lang)})' if lang=='cs' else f'(if target_mini {{{source(a[1],lang)}}} else {{{source(a[2],lang)}}})'
    if k=='clamp':return 'Math.Clamp('+','.join(source(x,lang) for x in a)+')' if lang=='cs' else '('+source(a[0],lang)+').clamp('+source(a[1],lang)+','+source(a[2],lang)+')'
    if k=='neg':return '(-'+source(a[0],lang)+')'
    return '('+source(a[0],lang)+{'add':'+','sub':'-','mul':'*','div':'/'}[k]+source(a[1],lang)+')'

def main():
    parser=argparse.ArgumentParser();parser.add_argument('--write',action='store_true',required=True);parser.add_argument('--output-root',type=Path,default=ROOT);args=parser.parse_args()
    output_root=args.output_root.resolve()
    if not output_root.is_relative_to(ROOT):raise ValueError('Output root must stay within RevoCore')
    rule_path=output_root/RULE.relative_to(ROOT)
    # Explicit order matches accepted PanelTransitionTimeline.At -> Advance.
    rates=json.loads(SCHEMA.read_bytes())['visual_boundary']['motion_rates']
    if set(rates)!={'fast','normal','slow'} or not (
        all(type(value) is float and math.isfinite(value) for value in rates.values())
        and rates['fast'] > rates['normal'] > rates['slow'] > 0
    ):
        raise ValueError('Invalid finite motion rates')
    delta=op('div',op('mul',op('div',op('mul',{'ticks':True},lit(1000)),var('frequency')),var('rate')),lit(220))
    progress=op('clamp',op('add',var('progress'),{'select':[var('target_mini'),delta,op('neg',delta)]}),lit(0),lit(1))
    t=op('clamp',var('value'),lit(0),lit(1))
    smooth=op('mul',op('mul',t,t),op('sub',lit(3),op('mul',lit(2),t)))
    rules={'schema':'revocore.visual.timeline.rules.v1','durationMilliseconds':220,'rates':rates,'rounding':'IEEE754 binary64 round-to-nearest ties-even each AST operation; no FMA/reassociation/fastmath; canonical+0 result','progress':progress,'smooth':smooth,'clockPolicy':{'frequency':'positive actualWin32QPF == CSharpStopwatch; noInstantdomain','futureOneTick':'admit elapsed0','futureAtLeastTwoTicks':'ClockFuture','stale':'i128 2*dt > 3*frequency','deadline':'now>=deadline => Expired, inheritedvisibleTail neverrenewed'},'sourceReference':{'path':REFERENCE.relative_to(ROOT).as_posix(),'sha256':hashlib.sha256(REFERENCE.read_bytes()).hexdigest()},'goldenOracle':'Fraction exact peroperation then correctlyrounded binary64; manualexact endpoints; independent of emitted Rust/CSharp source'}
    rule_path.parent.mkdir(parents=True,exist_ok=True);rule_path.write_text(json.dumps(rules,indent=2)+'\n',encoding='utf-8')
    rulehash=hashlib.sha256(rule_path.read_bytes()).hexdigest()
    cs='''// Generated from visual-timeline.rules.json; no product clock/native calls.
#nullable enable
using System;
namespace OpenRevo.ResidentProtocol;
public static class VisualTimelineMath
{
    public static double Progress(double progress,bool target_mini,long start,long timestamp,long ticksPerSecond,double rate)
    {
        if (!double.IsFinite(progress)||progress<0||progress>1||ticksPerSecond<=0||start<0||timestamp<0||!(RATECHECK)) throw new ArgumentOutOfRangeException();
        double frequency=ticksPerSecond;
        double result=EXPR;
        return result==0?0d:result;
    }
    public static string Clock(long start,long now,long frequency,long deadline)
    {
        if(start<0||now<0||frequency<=0||deadline<start)return "ClockMismatch";
        if(now<start && (Int128)start-now>1)return "ClockFuture";
        if(now>=start && 2*((Int128)now-start)>3*(Int128)frequency)return "ClockStale";
        return now>=deadline?"Expired":"Valid";
    }
    public static double Smooth(double value)=>SMOOTH;
}
'''.replace('EXPR',source(progress,'cs')).replace('SMOOTH',source(smooth,'cs')).replace(
        'RATECHECK',' || '.join(f'rate=={value!r}' for value in rates.values()))
    rs='''// Generated from visual-timeline.rules.json; no product clock/native calls.
pub const RULE_SHA256:&str="RULEHASH";
pub fn configured_rate(speed:&str)->Option<f64>{
    match speed{"off"=>None,RATEARMS _=>Some(NORMAL),}
}
pub fn progress(progress:f64,target_mini:bool,start:i64,timestamp:i64,ticks_per_second:i64,rate:f64)->Option<f64>{
    if !progress.is_finite()||!(0.0..=1.0).contains(&progress)||ticks_per_second<=0||start<0||timestamp<0||!(RATECHECK){return None;}
    let frequency=ticks_per_second as f64;
    let result=EXPR;
    Some(if result==0.0{0.0}else{result})
}
pub fn clock(start:i64,now:i64,frequency:i64,deadline:i64)->&'static str{
    if start<0||now<0||frequency<=0||deadline<start{return "ClockMismatch";}
    if now<start&&(start as i128)-(now as i128)>1{return "ClockFuture";}
    if now>=start&&2*((now as i128)-(start as i128))>3*(frequency as i128){return "ClockStale";}
    if now>=deadline{"Expired"}else{"Valid"}
}
pub fn smooth(value:f64)->f64{SMOOTH}
'''.replace('EXPR',source(progress,'rs')).replace('SMOOTH',source(smooth,'rs')).replace('RULEHASH',rulehash).replace(
        'RATECHECK',' || '.join(f'rate=={value!r}' for value in rates.values())).replace(
        'RATEARMS',' '.join(f'{json.dumps(name)}=>Some({value!r}),' for name,value in rates.items()
                            if name!='normal')).replace('NORMAL',repr(rates['normal']))
    out=output_root/'native/contracts/transport/generated-visual-boundary1/csharp/VisualTimelineMath.g.cs';out.parent.mkdir(parents=True,exist_ok=True);out.write_text(cs,encoding='utf-8',newline='\n')
    rsout=output_root/'native/src/OpenRevo.CoreBridge/src/resident/visual_transition_math.g.rs';rsout.parent.mkdir(parents=True,exist_ok=True);rsout.write_text(rs,encoding='utf-8',newline='\n')
    cases=[]
    params=[(0.0,True,0,0,10000000),(0.0,True,0,2200000,10000000),(1.0,False,0,2200000,10000000),(.25,True,10000000,10800000,10000000),(.75,False,10000000,10800000,10000000),(-0.0,True,50,49,10000000),(.5,False,50,48,10000000),(.5,True,0,15000000,10000000),(.5,True,0,15000001,10000000),(.1,True,9007199254740993,9007199255540993,10000000),(.7,False,0,9223372036854775806,9223372036854775807),(.9,True,1,2,3)]
    params=[(*row,rates['normal']) for row in params]
    frequency=10000000
    for name in ('fast','slow'):
        rate=rates[name]
        complete=math.ceil(Fraction(220*frequency,1000)/Fraction.from_float(rate))
        for initial,target in ((0.0,True),(1.0,False)):
            params.extend((initial,target,0,tick,frequency,rate) for tick in (complete-1,complete))
    for i,(p,target,start,now,freq,rate) in enumerate(params):
        deadline=min(9223372036854775807,start+3*freq//2)
        admission='ClockFuture' if start-now>1 else 'ClockStale' if now>=start and 2*(now-start)>3*freq else 'Expired' if now>=deadline else 'Valid'
        result=expected(progress,{'progress':p,'target_mini':target,'start':start,'timestamp':now,'frequency':float(freq),'rate':rate})
        if result==0:result=0.0
        cases.append({'id':f'ieee-{i:02d}','startProgressBits':b64(p),'rateBits':b64(rate),'targetMini':target,'startQpc':start,'nowQpc':now,'frequency':freq,'deadlineQpc':deadline,'expectedAdmission':admission,'expectedProgressBits':b64(result),'expectedComplete':result==(1.0 if target else 0.0)})
    for bits in ['7ff8000000000000','7ff0000000000000','bff0000000000000','4000000000000000']:
        cases.append({'id':'invalid-'+bits,'startProgressBits':bits,'rateBits':b64(rates['normal']),'targetMini':True,'startQpc':0,'nowQpc':1,'frequency':frequency,'deadlineQpc':15000000,'expectedAdmission':'InvalidProgress','expectedProgressBits':None,'expectedComplete':False})
    for bits in [b64(0.0),b64(1.25),'7ff8000000000000','7ff0000000000000']:
        cases.append({'id':'rate-'+bits,'startProgressBits':b64(0.0),'rateBits':bits,'targetMini':True,'startQpc':0,'nowQpc':1,'frequency':frequency,'deadlineQpc':15000000,'expectedAdmission':'InvalidRate','expectedProgressBits':None,'expectedComplete':False})
    golden={'schema':'revocore.visual.timeline.golden.v1','ruleAstSha256':rulehash,'mathSourceSha256':rules['sourceReference']['sha256'],'oracle':rules['goldenOracle'],'cases':cases}
    (rule_path.parent/'visual-timeline-golden.v1.json').write_text(json.dumps(golden,indent=2)+'\n',encoding='utf-8')
    print('Wrote sharedrules, canonicalgolden and pureRust/CSharp mirrors; no compiler/test executed.')

if __name__=='__main__':main()
