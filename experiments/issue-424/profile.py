"""Instrument a disposable serial tree only. One record per actual lean access."""
from pathlib import Path

def insert(file, needle, prefix):
    p = Path(file)
    s = p.read_text()
    assert s.count(needle) == 1
    p.write_text(s.replace(needle, prefix + needle))

insert("src/fast.rs", "            self.fast_run_cpu(Processor::Master, end)?;\n            #[cfg", """
            self.bus.trace_start(end);
""")
insert("src/fast.rs", "                cpu.step_lean(&mut bus)", """
                crate::bus::TRACE_PC.set(pc);
""")
insert("src/bus.rs", "        // Unlike a cache hit, this read", """
        self.trace_data(address, width, false);
""")
insert("src/bus.rs", "        self.note_write();\n        let high = address", """
        self.trace_data(address, width, true);
""")
with open("src/bus.rs", "a") as f:
    f.write("""
thread_local! {
    pub(crate) static TRACE_PC: Cell<u32> = const { Cell::new(0) };
    static START: Cell<(u64,[u8;256])> = const { Cell::new((0,[0;256])) };
}
impl Bus {
    pub(crate) fn trace_start(&self, end:u64) {
        START.set((end,self.high[0x2000..0x2100].try_into().unwrap()));
    }
}
""")
owner = "CpuBus<'_>"
with open("src/bus.rs","a") as f:
    f.write("impl "+owner+""" {
    fn trace_data(&self,a:u32,w:u32,store:bool) {
        if self.processor != Processor::Slave || !(0x06002000..0x06002100).contains(&a) {return}
        let (end,old)=START.get();
        let x=(a&255) as usize;
        let val=|data:&[u8]| data[x..x+w as usize].iter().fold(0u32,|v,b|v<<8|u32::from(*b));
        println!("{} {} {:x} {:x} {} {} {} {}",end,self.bus.fast_cpu_time(self.processor),
            TRACE_PC.get(),a,w,u8::from(store),val(&old),val(&self.bus.high[0x2000..]));
    }
}
""")
Path("examples/profile.rs").write_text("""
use saturn_rust::{Machine,Boot};
fn main(){
    let rom=std::fs::read(std::env::args().nth(1).unwrap()).unwrap();
    let mut m=Machine::new();
    m.reset(Boot::ExternalBios(&rom)).unwrap();
    m.set_fast_mode(true);
    m.set_lean_cpu(true);
    for _ in 0..2 { m.advance_frame().unwrap(); }
}
""")
