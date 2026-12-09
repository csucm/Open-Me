// Generated from visual-timeline.rules.json; no product clock/native calls.
pub const RULE_SHA256:&str="5814ebd03c0cad3173ac569c0cb2534b471950fd4a179a72aedd774e1bac37e0";
pub fn configured_rate(speed:&str)->Option<f64>{
    match speed{"off"=>None,"fast"=>Some(1.5), "slow"=>Some(0.625), _=>Some(1.0),}
}
pub fn progress(progress:f64,target_mini:bool,start:i64,timestamp:i64,ticks_per_second:i64,rate:f64)->Option<f64>{
    if !progress.is_finite()||!(0.0..=1.0).contains(&progress)||ticks_per_second<=0||start<0||timestamp<0||!(rate==1.5 || rate==1.0 || rate==0.625){return None;}
    let frequency=ticks_per_second as f64;
    let result=((progress+(if target_mini {(((((if timestamp <= start {0.0} else {(timestamp as u64).wrapping_sub(start as u64) as f64})*1000.0)/frequency)*rate)/220.0)} else {(-(((((if timestamp <= start {0.0} else {(timestamp as u64).wrapping_sub(start as u64) as f64})*1000.0)/frequency)*rate)/220.0))}))).clamp(0.0,1.0);
    Some(if result==0.0{0.0}else{result})
}
pub fn clock(start:i64,now:i64,frequency:i64,deadline:i64)->&'static str{
    if start<0||now<0||frequency<=0||deadline<start{return "ClockMismatch";}
    if now<start&&(start as i128)-(now as i128)>1{return "ClockFuture";}
    if now>=start&&2*((now as i128)-(start as i128))>3*(frequency as i128){return "ClockStale";}
    if now>=deadline{"Expired"}else{"Valid"}
}
pub fn smooth(value:f64)->f64{(((value).clamp(0.0,1.0)*(value).clamp(0.0,1.0))*(3.0-(2.0*(value).clamp(0.0,1.0))))}
