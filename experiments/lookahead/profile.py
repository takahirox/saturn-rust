"""Instrument a disposable baseline tree. Run from that tree."""
from pathlib import Path
p = Path("src/fast.rs")
s = p.read_text().replace('pub(crate) struct Fast {','''pub(crate) struct Fast {
    #[serde(skip)]
    profile: [u64; 22],
    #[serde(skip)]
    span: usize,''')
s = s.replace('let end = self.bus.main_clocks +', '''let before = [self.cpu.state().instructions, self.slave.state().instructions];
            let ext = self.bus.cpu_external_accesses.each_ref().map(|c|c.get());
            let writes = self.bus.fast_writes();
            let active = self.bus.slave_enabled;
            let busy = !self.bus.fast_bus_quiet();
            let dma = !self.bus.wait_dma_quiet() || !self.bus.scu.dma_idle();
            let reset = self.cpu_reset_vectors.iter().any(Option::is_some);
            let irq = self.nmi_pending || [Processor::Master,Processor::Slave].into_iter().any(|p|self.bus.fast_interrupt(p).is_some());
            let end = self.bus.main_clocks +''',1)
s = s.replace('// Devices follow', '''let a = self.cpu.state().instructions.saturating_sub(before[0]);
            let b = self.slave.state().instructions.saturating_sub(before[1]);
            let misses = (0..2).map(|i| self.bus.cpu_external_accesses[i].get().saturating_sub(ext[i])).sum::<u64>();
            let stores = self.bus.fast_writes().saturating_sub(writes);
            let poll = self.fast.idle.iter().any(Option::is_some) && a.min(b)<32;
            let p = &mut self.fast.profile;
            for (counter,n) in p.iter_mut().zip([1,active as u64,a,b,misses,stores,busy as u64,dma as u64,irq as u64,reset as u64,poll as u64]){
                *counter += n;
            }
            if active && a.min(b)>=32 && misses+stores==0 && !busy && !dma && !reset {
                p[11]+=a.min(b);
                self.fast.span+=1;
            } else { self.finish_span(); }
            // Devices follow''')
p.write_text(s+'''
impl Machine {
    fn finish_span(&mut self){
        let n=std::mem::take(&mut self.fast.span);
        if n!=0 {self.fast.profile[12+(n.ilog2() as usize).min(9)]+=1;}
    }
    pub fn counts(&mut self)->[u64;22]{
        self.finish_span();
        std::mem::take(&mut self.fast.profile)
    }
}
''')
p=Path("examples/lookahead.rs")
p.write_text(p.read_text().replace('// print counters','println!("{:?}",m.counts());'))
