//! Bringing the managed runtime up: main thread, thread groups, daemons.
use crate::class::*;
use crate::heap::*;
use crate::vm::*;

impl Vm {
    /// Run `Class.method(desc)` and report failures to the log.
    pub fn call_static(&mut self, c: &str, m: &str, d: &str, args: &[u32]) -> Result<u64, String> {
        let k = match self.load_class(c.as_bytes(), 0) { Ok(k) => k, Err(_) => return Err(format!("no class {c}")) };
        self.init_class(k)?;
        let id = match self.try_method(k, m, d) { Some(m) => m, None => return Err(format!("no method {c}.{m}{d}")) };
        self.run_method(id, args)
    }
    pub fn call_virtual(&mut self, o: Ref, m: &str, d: &str, args: &[u32]) -> Result<u64, String> {
        let c = self.heap.class_of(o);
        let id = match self.try_method(c, m, d) { Some(m) => m, None => return Err(format!("no method {}.{m}{d}", self.cls(c).name())) };
        let id = self.select(c, id);
        let mut v = vec![o];
        v.extend_from_slice(args);
        self.run_method(id, &v)
    }
    pub fn init_class(&mut self, c: ClassId) -> Result<(), String> {
        if self.cls(c).status == Status::Initialized { return Ok(()); }
        // Class.forName(name, true, loader) semantics, on a host thread
        let l = self.loaders[self.cls(c).loader() as usize].obj;
        let n = self.cls(c).name();
        let n = self.str_new(&n);
        let cc = self.k.class;
        let m = self.method(cc, "classForName", "(Ljava/lang/String;ZLjava/lang/ClassLoader;)Ljava/lang/Class;");
        self.run_method(m, &[n, 1, l]).map(|_| ())
    }
    /// Everything ART does between creating the heap and calling main().
    pub fn start(&mut self) -> Result<(), String> {
        if self.indexes.is_empty() { let b = self.boot_dexes.clone(); crate::loader::index(self, &b); }
        self.bootstrap();
        let main = self.new_thread("main");
        self.main_tid = main;
        self.thread(main).wait = Wait::Never;
        // a bare peer first, so that currentThread() works while initialising
        let th = self.heap.new_obj(self.k.thread);
        self.thread(main).peer = th;
        self.heap.w64(th, self.k.th_peer, main as u64);
        let tg = self.boot("Ljava/lang/ThreadGroup;");
        self.init_class(tg)?;
        let f = self.static_by_name(tg, "mainThreadGroup");
        self.k.main_group = self.static_get(f) as Ref;
        let f = self.static_by_name(tg, "systemThreadGroup");
        self.k.sys_group = self.static_get(f) as Ref;
        let n = self.str_new("main");
        let g = self.k.main_group;
        let peer = self.thread(main).peer;
        let tc = self.k.thread;
        self.init_class(tc)?;
        let m = self.method(tc, "<init>", "(Ljava/lang/ThreadGroup;Ljava/lang/String;IZ)V");
        self.run_method(m, &[peer, g, n, 5, 0])?;
        let peer = self.thread(main).peer;
        self.heap.w64(peer, self.k.th_peer, main as u64);
        for c in ["Ljava/lang/System;", "Ljava/lang/ref/FinalizerReference;", "Llibcore/util/EmptyArray;"] { let c = self.boot(c); self.init_class(c)?; }
        Ok(())
    }
    /// The two daemons that matter: clearing references and finalizers.
    pub fn start_daemons(&mut self) -> Result<(), String> {
        for d in ["Ljava/lang/Daemons$ReferenceQueueDaemon;", "Ljava/lang/Daemons$FinalizerDaemon;"] {
            let c = self.boot(d);
            self.init_class(c)?;
            let f = self.static_by_name(c, "INSTANCE");
            let o = self.static_get(f) as Ref;
            self.call_virtual(o, "start", "()V", &[])?;
        }
        Ok(())
    }
}
