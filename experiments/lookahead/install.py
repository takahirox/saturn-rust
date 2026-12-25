"""Apply only to a disposable clean d4a8996 tree."""
from pathlib import Path
from shutil import copyfile
here = Path(__file__).resolve().parent
def edit(name,old,new):
    p=Path(name)
    s=p.read_text()
    assert s.count(old)==1, (name,old)
    p.write_text(s.replace(old,new))

def append(name, code):
    with open(name,'a') as f:
        f.write(code)

copyfile(here/'window.rs','src/fast/window.rs')
edit('src/fast.rs','pub(crate) struct Fast {','''pub(crate) struct Fast {
    #[serde(skip)]
    policy: window::Policy,''')
edit('src/fast.rs','while self.frames() < target {','''let mut batch=window::Batch::new();
        while self.frames() < target {''')
edit('src/fast.rs','let end = self.bus.main_clocks + u64::from(self.bus.fast_main_span(SLICE));','''let end = self.bus.main_clocks + u64::from(self.bus.fast_main_span(SLICE));
            if !self.publish(end,&mut batch){''')
edit('src/fast.rs','// Devices follow the CPUs','}\n            // Devices follow the CPUs')
append('src/fast.rs','\nmod window;\n')
append('src/cpu.rs','''
impl Cpu {
    pub(crate) fn private_scalar(op:u16)->bool {
        timing::instruction(op).prepared_scalar().is_some()
    }
}
''')
append('src/bus/remote_sound.rs','''
impl Bus {
    pub(crate) fn look_yield(&self,elapsed:u32)->bool{
        let l=&self.remote_sound;
        l.enabled && (!l.remote || l.time-l.frontier+u64::from(elapsed)>=l.interval)
    }
}
''')
append('src/bus.rs','''
impl RelaxedFetch {
    pub(crate) fn private_hit()->Self { Self(RelaxedSource::Hit) }
}
impl Bus {
    #[cfg(not(any(test,feature="sound-worker")))]
    pub(crate) fn look_yield(&self,_:u32)->bool{false}
    pub(crate) fn look_allowed(&self)->bool{!self.smpc.busy()}
    pub(crate) fn look_deadline(&self)->u32{self.fast_device_deadline(true)}
    pub(crate) fn look_word(&self,p:Processor,pc:u32)->Option<u16>{
        self.cache[p as usize].borrow().relaxed_peek::<2>(pc).map(|(bytes,_)|u16::from_be_bytes(bytes))
    }
    pub(crate) fn look_long(&self,p:Processor,pc:u32)->Option<([u8;4],crate::cache::CacheTouch)>{
        self.cache[p as usize].borrow().relaxed_peek::<4>(pc)
    }
    pub(crate) fn look_commit(&mut self,p:Processor,word:Option<(u32,u16)>,lru:[u8;64]){
        self.instruction_word[p as usize].set(word);
        self.cache[p as usize].get_mut().commit_replacement_state(lru);
    }
}
''')
append('src/wasm.rs','''
#[wasm_bindgen]
impl Emulator {
    pub fn look_mode(&mut self, mode:u8){self.machine.look_mode(mode);}
    pub fn look_counts(&mut self)->Vec<u64>{self.machine.look_counts()}
}
''')
copyfile(here/'native.rs','examples/lookahead.rs')
edit('examples/lookahead.rs','m.set_fast_mode(true);','''m.set_fast_mode(true);
        m.look_mode(std::env::var("MODE").unwrap().parse().unwrap());''')
edit('examples/lookahead.rs','// reset counters','m.look_counts();')
edit('examples/lookahead.rs','// print counters','println!("{:?}",m.look_counts());')
copyfile(here/'guards.rs','src/fast/guards.rs')
copyfile(Path('../guests/cpu-dual.bin'),'lookahead.bin')
append('src/fast/window.rs','\n#[cfg(test)]\ninclude!("guards.rs");\n')
