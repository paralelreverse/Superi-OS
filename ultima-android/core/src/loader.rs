// Some texts follow Android (Apache-2.0), see NOTICE
//! Application class loaders. The stock loader classes are followed in Rust;
//! anything an app wrote itself is asked through its loadClass().
use crate::class::*;
use crate::dex::Index;
use crate::heap::*;
use crate::vm::*;

/// The question behind `t`, if it is one to an app's own loader, comes from Class.forName: whatever that
/// loader throws, the answer is a ClassNotFoundException.
pub fn by_name(mut t: Trap) -> Trap { if let Trap::Call(c) = &mut t { if matches!(c.st.len(), 2 | 4) { c.st.push(0); } } t }
pub fn load_from(vm: &mut Vm, desc: &[u8], h: u32, loader: u32) -> Result<ClassId, Trap> {
    let me = vm.t().id;
    let found = find(vm, desc, h, vm.loaders[loader as usize].obj, 0)?;
    // the question is answered: the next time everybody is asked again
    if !matches!(found, Found::Ask(_)) && !vm.refused.is_empty() { vm.refused.retain(|x| (x.0, x.1) != (me, h)); }
    match found {
        Found::Yes(c) => { if vm.cls(c).loader() != loader && vm.find_loaded(desc, h, loader).is_none() { vm.alias_class(c, loader); } Ok(c) }
        Found::No => Err(vm.no_class(desc)),
        Found::Ask(l) => {
            // unknown loader: call it, then retry the whole lookup
            let name = pretty(desc);
            let s = vm.str_new(&name);
            let c = vm.heap.class_of(l);
            let m = vm.method(c, "loadClass", "(Ljava/lang/String;)Ljava/lang/Class;");
            let m = vm.select(c, m);
            // somewhere above the loader that was asked (hot fixes and plugins put one of their own there): if it does not know the class, the next one is asked
            if l != vm.loaders[loader as usize].obj {
                let id = crate::natives::lang::loader_id(vm, l);
                return Err(Trap::call(m, &[l, s]).then(|vm, st, r| {
                    let cn = vm.boot("Ljava/lang/ClassNotFoundException;");
                    match r {
                        Ok(v) if v != 0 => return answered(vm, v as u32, st[3], st[1], st.len() > 4),
                        Err(e) => { let ec = vm.heap.class_of(e); if !vm.instance_of(ec, cn) { return Err(if st.len() > 4 { by_loader(vm, st[1], e) } else { Trap::Throw(e) }); } }
                        _ => {}
                    }
                    let t = vm.t();
                    vm.refused.push((t.id, st[2], st[3], t.fp));
                    Ok(0)
                }, &[l, s, h, id], 3).catching().retry());
            }
            Err(Trap::call(m, &[l, s]).then(|vm, st, r| {
                let l = crate::natives::lang::loader_id(vm, st[0]);
                match r {
                    Ok(v) if v != 0 => answered(vm, v as u32, l, st[1], st.len() > 2),
                    Ok(_) if st.len() > 2 => Err(Trap::New("Ljava/lang/ClassNotFoundException;", vm.str_get(st[1]))),
                    Ok(_) => Err(Trap::New("Ljava/lang/NoClassDefFoundError;", vm.str_get(st[1]))),
                    Err(e) if st.len() > 2 => Err(by_loader(vm, st[1], e)),
                    Err(e) => {
                        let ec = vm.heap.class_of(e);
                        let cn = vm.boot("Ljava/lang/ClassNotFoundException;");
                        if vm.instance_of(ec, cn) { Err(Trap::New("Ljava/lang/NoClassDefFoundError;", vm.str_get(st[1]))) } else { Err(Trap::Throw(e)) }
                    }
                }
            }, &[l, s], 3).catching().retry())
        }
    }
}
/// ClassNotFoundException for a class whose loader has thrown `e`
fn by_loader(vm: &mut Vm, name: Ref, e: Ref) -> Trap {
    let k = vm.boot("Ljava/lang/ClassNotFoundException;");
    let o = vm.heap.new_obj(k);
    let m = vm.method(k, "<init>", "(Ljava/lang/String;Ljava/lang/Throwable;)V");
    Trap::call(m, &[o, name, e]).then(|_, st, _| Err(Trap::Throw(st[0])), &[o], 1)
}
/// A loader of the app has given class `v` when it was asked for `name`.
fn answered(vm: &mut Vm, v: Ref, l: u32, name: Ref, by_name: bool) -> NRes {
    let c = vm.class_from_mirror(v);
    let k = vm.cls(c);
    let (got, want) = (pretty(k.desc()), vm.str_get(name));
    // it would be asked again and again
    if got != want { return Err(Trap::New(if by_name { "Ljava/lang/ClassNotFoundException;" } else { "Ljava/lang/NoClassDefFoundError;" }, format!("Initiating class loader returned class {got} instead of {want}."))); }
    if vm.find_loaded(k.desc(), crate::dex::hash_bytes(k.desc()), l).is_none() { vm.alias_class(c, l); }
    Ok(0)
}
enum Found { Yes(ClassId), No, Ask(Ref) }
/// A class in the files of a loader and of those above it, as long as all of them are Android's own: no code of the app is asked. None, too, if it cannot be loaded; whoever
/// loads it says why.
pub fn stock(vm: &mut Vm, desc: &[u8], h: u32, loader: u32) -> Result<Option<ClassId>, Trap> {
    if desc[0] != b'L' || !ours(vm, vm.loaders[loader as usize].obj, 0) { return Ok(None); }
    match vm.load_class(desc, loader) { Ok(c) => Ok(Some(c)), Err(Trap::New(..) | Trap::Throw(_)) => Ok(None), Err(t) => Err(t) }
}
/// Is this loader Android's own, and all those it asks?
fn ours(vm: &mut Vm, l: Ref, depth: u32) -> bool {
    if l == 0 { return true; }
    let k = vm.heap.class_of(l);
    let d = vm.cls(k).desc();
    if d == b"Ljava/lang/BootClassLoader;" { return true; }
    if depth > 20 || !files(d) { return false; }
    let (parent, sl) = (vm.get_field(l, "parent") as Ref, vm.get_field(l, "sharedLibraryLoaders") as Ref);
    ours(vm, parent, depth + 1) && (sl == 0 || (0..vm.heap.len(sl)).all(|i| { let x = vm.heap.aget(sl, i); ours(vm, x, depth + 1) }))
}
/// The loaders that look into files, exactly these: whoever extends one may have another opinion
fn files(d: &[u8]) -> bool { matches!(d, b"Ldalvik/system/PathClassLoader;" | b"Ldalvik/system/DexClassLoader;" | b"Ldalvik/system/InMemoryDexClassLoader;" | b"Ldalvik/system/DelegateLastClassLoader;") }

fn find(vm: &mut Vm, desc: &[u8], h: u32, l: Ref, depth: u32) -> Result<Found, Trap> {
    if l == 0 || depth > 20 { return Ok(Found::No); }
    let lc = vm.heap.class_of(l);
    let ld = vm.cls(lc).desc();
    if ld == b"Ljava/lang/BootClassLoader;" { return Ok(Found::No); } // searched already
    let id = crate::natives::lang::loader_id(vm, l);
    // (whoever asks for a class has looked among those of the first loader, and nothing has happened since)
    if depth != 0 { if let Some(c) = vm.find_loaded(desc, h, id) { return Ok(Found::Yes(c)); } }
    let last = ld == b"Ldalvik/system/DelegateLastClassLoader;";
    if !files(ld) {
        let me = vm.t().id;
        return Ok(if vm.refused.iter().any(|x| (x.0, x.1, x.2) == (me, h, id)) { Found::No } else { Found::Ask(l) });
    }
    let parent = vm.get_field(l, "parent") as Ref;
    if !last { match find(vm, desc, h, parent, depth + 1)? { Found::No => {} f => return Ok(f) } }
    let sl = vm.get_field(l, "sharedLibraryLoaders") as Ref;
    if sl != 0 { for i in 0..vm.heap.len(sl) { let x = vm.heap.aget(sl, i); match find(vm, desc, h, x, depth + 1)? { Found::No => {} f => return Ok(f) } } }
    let pl = vm.get_field(l, "pathList") as Ref;
    if pl != 0 {
        let el = vm.get_field(pl, "dexElements") as Ref;
        if el != 0 {
            for i in 0..vm.heap.len(el) {
                let e = vm.heap.aget(el, i);
                let df = if e != 0 { vm.get_field(e, "dexFile") as Ref } else { 0 };
                if df == 0 { continue; }
                let ck = vm.get_field(df, "mCookie") as Ref;
                if let Some(c) = from_cookie(vm, desc, h, ck, id)? { return Ok(Found::Yes(c)); }
            }
        }
    }
    if last { return find(vm, desc, h, parent, depth + 1); }
    Ok(Found::No)
}
/// Look a class up in the dex files behind a DexFile cookie.
pub fn from_cookie(vm: &mut Vm, desc: &[u8], h: u32, ck: Ref, loader: u32) -> Result<Option<ClassId>, Trap> {
    if ck == 0 { return Ok(None); }
    let mut last = u32::MAX;
    for j in 1..vm.heap.len(ck) {
        let d = vm.heap.r64(ck, 8 + j * 8) as u32 - 1;
        let set = vm.dexes[d as usize].set;
        if set == last { continue; }
        last = set;
        if let Some((d, def)) = vm.indexes[set as usize].find(&vm.dexes, desc, h) {
            let dx = &mut vm.dexes[d as usize];
            if dx.loader == u32::MAX { dx.loader = loader; }
            let l = dx.loader;
            return Ok(Some(vm.define(d, def, l, h, l == loader)?));
        }
    }
    Ok(None)
}

/// A cookie is a long[]: slot 0 is unused, the rest are dex numbers plus one.
fn cookie(vm: &mut Vm, ids: &[u32]) -> Ref { let mut v = vec![0i64]; v.extend(ids.iter().map(|d| *d as i64 + 1)); vm.arr_longs(&v) }
fn ids(vm: &Vm, ck: Ref) -> Vec<u32> { if ck == 0 { vec![] } else { (1..vm.heap.len(ck)).map(|j| vm.heap.r64(ck, 8 + j * 8) as u32 - 1).collect() } }
/// Map every dex of an archive (or a bare dex file).
pub fn open_dex(vm: &mut Vm, path: &str) -> Result<Vec<u32>, String> {
    let d = vm.ext.files.map_file(path).ok_or_else(|| format!("No such file: {path}"))?;
    if crate::dex::Dex::whole(d) { let v = vec![vm.add_dex(d, path, u32::MAX)]; index(vm, &v); came(vm, &v); return Ok(v); }
    let z = crate::zip::Zip::parse(d, path).ok_or_else(|| format!("Not an archive: {path}"))?;
    let mut v = vec![];
    for i in 1.. {
        let n = if i == 1 { "classes.dex".to_string() } else { format!("classes{i}.dex") };
        match crate::fw::inflate_cached(vm, &z, &n) { Some(d) if !crate::dex::Dex::whole(d) => return Err(format!("{path}: {n} is no dex file")), Some(d) => v.push(vm.add_dex(d, &format!("{path}!{n}"), u32::MAX)), None => break }
    }
    if v.is_empty() { return Err(format!("no classes.dex in {path}")); }
    for c in v.chunks(60) { index(vm, c); }
    came(vm, &v);
    Ok(v)
}
fn came(vm: &mut Vm, v: &[u32]) {
    crate::near::came(vm, v);
    #[cfg(target_arch = "x86_64")]
    crate::dj::kept::came(vm, v);
}
/// Give a group of dex files its class index, from the cache if it is there.
pub fn index(vm: &mut Vm, v: &[u32]) -> u32 {
    let dir = vm.ext.fw.cache_dir.clone();
    let name = format!("classes-{:016x}.idx", Index::key(&vm.dexes, v));
    let p = format!("{dir}/{name}");
    let mut ix = None;
    // a system image can bring the index of its own code
    if v.first().map_or(false, |d| vm.dexes[*d as usize].loader == 0) { if let Some(m) = vm.ext.files.map_file(&format!("/system/framework/{name}")) { ix = Index::sound(m, &vm.dexes, v, false).or_else(|| Index::sound(m, &vm.dexes, v, true)).map(|m| Index::mapped(m, v)); } }
    if ix.is_none() && !dir.is_empty() { if let Some(m) = vm.ext.files.map_file(&p) { ix = Index::sound(m, &vm.dexes, v, true).map(|m| Index::mapped(m, v)); } }
    let ix = match ix {
        Some(i) => i,
        None => {
            let host = &mut vm.host;
            let b = Index::build(&vm.dexes, v, |d| host.forget(d));
            let mut r = None;
            if !dir.is_empty() {
                // under its name only when all of it is there
                let part = format!("{p}.new");
                if let Ok(fd) = vm.ext.files.open(&part, 0o1101, 0o600) {
                    let whole = [b.bytes(), &Index::END].iter().all(|x| vm.ext.files.write(fd, x, None) == Ok(x.len()));
                    let _ = vm.ext.files.close(fd);
                    if !whole || vm.ext.files.fs.rename(&part, &p).is_err() { let _ = vm.ext.files.fs.remove(&part, Some(false)); }
                    if let Some(m) = vm.ext.files.map_file(&p) { r = Index::sound(m, &vm.dexes, v, true).map(|m| Index::mapped(m, v)); }
                }
            }
            r.unwrap_or(b)
        }
    };
    let id = vm.indexes.len() as u32;
    vm.indexes.push(ix);
    for d in v { vm.dexes[*d as usize].set = id; }
    if !dir.is_empty() { let name = name.replace("classes-", "facts-"); crate::facts::came(vm, v, format!("{dir}/{name}"), v.first().filter(|d| vm.dexes[**d as usize].loader == 0).map(|_| format!("/system/framework/{name}"))); }
    id
}
pub fn register(n: &mut Nats) {
    n.class("Ldalvik/system/DexFile;");
    n.n("openDexFileNative", |vm, a| {
        let p = vm.str_get(a.r(0));
        match open_dex(vm, &p) { Ok(v) => Ok(cookie(vm, &v) as u64), Err(e) => Err(Trap::New("Ljava/io/IOException;", e)) }
    });
    n.n("openInMemoryDexFilesNative", |vm, a| {
        let (bufs, arrs) = (a.r(0), a.r(1));
        let (mut v, mut parts) = (vec![], vec![]);
        for i in 0..vm.heap.len(bufs) {
            let (s, e) = (vm.heap.r32(a.r(2), 8 + i * 4) as usize, vm.heap.r32(a.r(3), 8 + i * 4) as usize);
            let arr = vm.heap.aget(arrs, i);
            let d = if arr != 0 { vm.heap.bytes(arr)[s..e].to_vec() } else { let b = vm.heap.aget(bufs, i); let p = vm.get_field(b, "address") as usize as *const u8; unsafe { std::slice::from_raw_parts(p.add(s), e - s) }.to_vec() };
            if !crate::dex::Dex::whole(&d) { return Err(Trap::New("Ljava/io/IOException;", "Failed to open dex files from memory: bad dex file".into())); }
            parts.push(d);
        }
        for d in parts { v.push(vm.add_dex(Box::leak(d.into_boxed_slice()), "<memory>", u32::MAX)); }
        for c in v.chunks(60) { index(vm, c); }
        Ok(cookie(vm, &v) as u64)
    });
    n.n("defineClassNative", |vm, a| {
        if a.r(0) == 0 || a.r(2) == 0 { return Ok(0); }
        let n = vm.str_get(a.r(0));
        let d = format!("L{};", n.replace('.', "/"));
        let h = crate::dex::hash_bytes(d.as_bytes());
        let l = if a.r(1) == 0 { 0 } else { crate::natives::lang::loader_id(vm, a.r(1)) };
        if let Some(c) = vm.find_loaded(d.as_bytes(), h, l) { return Ok(vm.mirror(c) as u64); }
        match from_cookie(vm, d.as_bytes(), h, a.r(2), l)? { Some(c) => Ok(vm.mirror(c) as u64), None => Ok(0) }
    });
    n.n("getClassNameList", |vm, a| {
        let mut v = vec![];
        for d in ids(vm, a.r(0)) { let dx = vm.dex(d); for i in 0..dx.n_classes { v.push(pretty(dx.type_desc(dx.class_def(i).type_idx))); } }
        Ok(vm.arr_strs(&v) as u64)
    });
    n.n("closeDexFile", |_, _| Ok(1));
    for s in ["isDexOptNeeded", "getDexOptNeeded", "isBackedByOatFile", "setTrusted", "verifyInBackgroundNative", "getClassLoaderContext", "getDexFileOutputPaths", "isProfileGuidedCompilerFilter"] { n.n(s, |_, _| Ok(0)); }
    n.n("isValidCompilerFilter", |_, _| Ok(1));
    n.n("getStaticSizeOfDexFile", |vm, a| Ok(ids(vm, a.r(0)).iter().map(|d| vm.dex(*d).data.len() as u64).sum()));
    n.n("getNonProfileGuidedCompilerFilter", |_, a| Ok(a.r(0) as u64));
    n.n("getSafeModeCompilerFilter", |_, a| Ok(a.r(0) as u64));
    n.n("getDexFileStatus", |vm, _| Ok(vm.str_new("[status=run-in-place] [reason=tinydroid]") as u64));
    n.n("getDexFileOptimizationStatus", |vm, _| Ok(vm.arr_strs(&["run-in-place".into(), "tinydroid".into()]) as u64));
    n.class("Lcom/android/internal/os/ClassLoaderFactory;");
    n.n("createClassloaderNamespace", |_, _| Ok(0));
}
