//! Many small shaders: does every operation and built-in function give what Mesa gives?
use crate::*;
const N: i32 = 48;
const VS3: &str = "#version 300 es\nin vec4 a_pos;in vec4 a_uv;in vec4 a_col;out vec4 a;out vec4 b;out vec4 c;flat out ivec4 ia;flat out uvec4 ua;void main(){gl_Position=a_pos;a=a_uv;b=a_col;c=a_uv.wzyx*0.5+a_col*0.25;ia=ivec4(a_uv*7.0);ua=uvec4(abs(a_col)*9.0);}";
// a and b: -2..2 each part different, c: between. ia, ua: whole numbers, flat
const E3: &[&str] = &[
    "a+b", "a-b", "a*b", "a/b", "-a", "a.xxyy+b.wzyx", "a*2.0+1.0", "vec4(a.xyz,1.0)", "vec4(a.xy,b.zw)", "vec4(1,2,3,4)*a",
    "radians(a*90.0)", "degrees(a)", "sin(a*3.0)", "cos(a*3.0)", "tan(a*0.6)", "asin(a*0.5)", "acos(a*0.5)", "atan(a*3.0)", "atan(a,b)", "sinh(a)", "cosh(a)", "tanh(a)", "asinh(a)", "acosh(abs(a)+1.1)", "atanh(a*0.45)",
    "pow(abs(a)+0.1,b)", "exp(a)", "log(abs(a)+0.1)", "exp2(a)", "log2(abs(a)+0.1)", "sqrt(abs(a))", "inversesqrt(abs(a)+0.01)",
    "abs(a)", "sign(a)", "floor(a*3.0)", "trunc(a*3.0)", "round(a*3.3)", "roundEven(a*3.3)", "ceil(a*3.0)", "fract(a*3.0)", "mod(a,b)", "mod(a,0.7)", "min(a,b)", "min(a,0.3)", "max(a,b)", "max(a,-0.3)", "clamp(a,-0.5,0.5)", "clamp(a,min(b,c),max(b,c))", "mix(a,b,c)", "mix(a,b,0.3)", "mix(a,b,lessThan(a,c))", "step(a,b)", "step(0.2,b)", "smoothstep(-1.0,1.0,a)", "smoothstep(min(b,c)-0.1,max(b,c)+0.1,a)",
    "vec4(length(a),length(a.xyz),length(a.xy),length(a.x))", "vec4(distance(a,b))", "vec4(dot(a,b),dot(a.xyz,b.xyz),dot(a.xy,b.xy),dot(a.x,b.x))", "vec4(cross(a.xyz,b.xyz),1.0)", "normalize(a)", "vec4(normalize(a.xyz),1.0)", "faceforward(a,b,c)", "reflect(a,normalize(b))", "refract(normalize(a),normalize(b),0.8)",
    "vec4(lessThan(a,b))", "vec4(lessThanEqual(a,b))", "vec4(greaterThan(a,b))", "vec4(greaterThanEqual(a,b))", "vec4(equal(ia,ia.wzyx))", "vec4(notEqual(floor(a),floor(b)))", "vec4(any(lessThan(a,b)),all(lessThan(a,b)),not(lessThan(a.xy,b.xy)))", "vec4(isnan(a))", "vec4(isinf(a/0.0))",
    "vec4(floatBitsToInt(a))", "vec4(floatBitsToUint(abs(a)))", "intBitsToFloat(floatBitsToInt(a))", "vec4(unpackHalf2x16(packHalf2x16(a.xy)),unpackSnorm2x16(packSnorm2x16(a.zw)))", "vec4(unpackUnorm2x16(packUnorm2x16(a.xy)),0,0)", "vec4(unpackHalf2x16(1234567u),unpackSnorm2x16(0x7fff8001u))",
    "vec4(ia+ivec4(3,5,7,9))", "vec4(ia-2)", "vec4(ia*ia.yxwz)", "vec4(ia/3)", "vec4(ia%5)", "vec4(ua/3u)", "vec4(ua%5u)", "vec4(-ia)", "vec4(~ia)", "vec4(ia&7)", "vec4(ia|8)", "vec4(ia^21)", "vec4(ia<<2)", "vec4(ia>>1)", "vec4(ua<<2)", "vec4(ua>>1)", "vec4(abs(ia))", "vec4(sign(ia))", "vec4(min(ia,ia.wzyx))", "vec4(max(ia,2))", "vec4(clamp(ia,-3,4))", "vec4(min(ua,3u))", "vec4(max(ua,ua.yxwz))", "vec4(ia.x<ia.y,ia.x<=ia.y,ia.x>ia.y,ia.x>=ia.y)", "vec4(ua.x<ua.y,ua.x==ua.y,ua.x!=ua.y,ua.x>=ua.y)", "vec4(int(a.x*5.0),uint(abs(a.y)*5.0),bool(ia.z),float(ia.w))", "vec4(ivec4(a*5.7))", "vec4(uvec4(abs(a)*5.7))",
    "a.x>0.0?a:b", "vec4(a.x>0.0&&b.x>0.0,a.x>0.0||b.x>0.0,a.x>0.0^^b.x>0.0,!(a.x>0.0))", "vec4(a==b,a!=b,ia==ia,a.xy==a.xy)",
    "mat4(a,b,c,a+b)*c", "c*mat4(a,b,c,a+b)", "(mat4(a,b,c,a+b)*mat4(b,c,a,a-b))[2]", "vec4(mat3(a.xyz,b.xyz,c.xyz)*a.yzw,1)", "vec4(mat2(a)*b.xy,b.zw*mat2(c))", "transpose(mat4(a,b,c,a+b))[1]", "vec4(determinant(mat4(a,b,c,a.yxwz+b.zwxy)),determinant(mat3(a.xyz,b.xyz,c.zxy)),determinant(mat2(a)),1)", "vec4(inverse(mat2(a))*b.xy,0,1)", "vec4(inverse(mat3(a.xyz+vec3(3,0,0),b.xyz+vec3(0,3,0),c.xyz+vec3(0,0,3)))*b.xyz,1)", "inverse(mat4(a+vec4(4,0,0,0),b+vec4(0,4,0,0),c+vec4(0,0,4,0),a.wzyx+vec4(0,0,0,4)))*b", "matrixCompMult(mat4(a,b,c,a),mat4(b,b,a,c))[3]", "outerProduct(a,b)[1]", "vec4(mat3x2(a.xyz,b.xyz)*c.xyz,mat2x3(a.xyz,b.xyz)*c.xy).xyzw", "vec4(mat3(mat4(a,b,c,a))[1],mat4(mat2(a))[2].z)", "mat4(2.0)*a", "(mat4(a,b,c,a)+mat4(1.0))[0]", "(mat4(a,b,c,a)*0.5)[1]", "(mat4(a,b,c,a)/2.0)[1]", "vec4(mat4(a,b,c,a)[int(abs(a.x))])", "vec4(a[ia.x&3],b[1],0,0)",
    "vec4(gl_FragCoord.xy*0.1,gl_FragCoord.z,gl_FragCoord.w)", "dFdx(a)*30.0", "dFdy(b)*30.0", "fwidth(a)*30.0",
];
// whole bodies: they set `r`
const B3: &[&str] = &[
    "float s=0.0;for(int i=0;i<10;i++){s+=a.x*float(i);}r=vec4(s);",
    "float s=0.0;for(int i=0;i<20;i++){if(s>abs(a.x)*20.0)break;s+=abs(b.x);}r=vec4(s);",
    "float s=0.0;for(int i=0;i<20;i++){if(i%3==1)continue;if(float(i)>a.x*10.0)continue;s+=1.0;}r=vec4(s);",
    "int n=0;float x=abs(a.x)*50.0;while(x>1.0){x*=0.5;n++;}r=vec4(n,x,0,0);",
    "int n=0;float x=abs(a.x)*5.0;do{x*=0.7;n+=2;}while(x>abs(b.y));r=vec4(n,x,0,0);",
    "vec2 z=vec2(0);vec2 q=a.xy;int k=0;for(;k<40;k++){z=vec2(z.x*z.x-z.y*z.y,2.0*z.x*z.y)+q;if(dot(z,z)>4.0)break;}r=vec4(float(k)/40.0,z*0.01,0);",
    "float s=0.0;for(int i=0;i<6;i++){for(int j=0;j<6;j++){if(j>i&&a.x>0.0)break;s+=float(i*j)*b.x;}if(s>10.0)break;}r=vec4(s);",
    "switch(ia.x&3){case 0:r=a;break;case 1:r=b;case 2:r+=vec4(1);break;default:r=c;}",
    "switch(int(abs(a.x)*4.0)){case 5:case 1:r=a;break;case 2:if(b.x>0.0){r=b;break;}r=c;case 3:r+=vec4(2);break;default:r=vec4(7);}",
    "r=f(a,b.x);", "r=g(a);", "vec4 t=a;h(t,r);r+=t;", "S s=S(a.xyz,b.x,int[3](1,2,3));s.p.y+=2.0;S u=s;u.k[1]=9;r=vec4(u.p,float(u.k[1]+s.k[1])+u.q);",
    "float v[5]=float[5](a.x,a.y,a.z,a.w,b.x);float s=0.0;for(int i=0;i<5;i++)s+=v[i]*float(i);r=vec4(s,v[ia.x&3],v[4],float(v.length()));",
    "float v[4];for(int i=0;i<4;i++)v[i]=a[i]*2.0;v[ia.y&3]=5.0;r=vec4(v[0],v[1],v[2],v[3]);",
    "vec4 t=a;t[ia.x&3]=3.0;t.zx=b.xy;t.w+=1.0;t.xy*=2.0;r=t;", "mat3 m=mat3(1.0);m[1]=a.xyz;m[2][0]=4.0;m[ia.x&1].y+=1.0;r=vec4(m*b.xyz,1);",
    "int i=3;int j=i++ + ++i;float q=a.x;q-=1.0;q*=q;q/=3.0;j<<=2;j|=1;j^=6;j%=100;r=vec4(i,j,q--,q);",
    "if(a.x>0.0){if(a.y>0.0)r=vec4(1);else r=vec4(2);}else if(b.x>0.0)r=vec4(3,b.xyz);else{r=a;r.x=9.0;}",
    "if(a.x>0.5){r=vec4(sin(a.x),cos(a.y),tan(a.z*0.3),exp(a.w));r=r*r+sqrt(abs(b));r=normalize(r)*length(a)+pow(abs(b),vec4(1.5));}else r=b;",
    "bool q=false;for(int i=0;i<8&&!q;i++){q=float(i)*0.3>abs(a.x);r=vec4(i);}", "vec3 p=vec3(a.xy,-3.0);vec3 d=normalize(vec3(b.xy*0.2,1.0));float t=0.0;for(int i=0;i<30;i++){float e=length(p+d*t)-1.5;if(e<0.001)break;t+=e;if(t>10.0){t=-1.0;break;}}r=vec4(t);",
    "float x=a.x;x=x>0.0?(x>0.5?1.0:2.0):(b.x>0.0?3.0:4.0);r=vec4(x);", "r=vec4(rec(4),fact(5),fib(7),0);", "const float K=2.0*3.0+1.0;const vec3 V=vec3(K,K*2.0,1);const int M[3]=int[](1,2,4);r=vec4(V*a.x,M[2]);",
    "ivec4 t=ia;t.x=t.y>2?t.x+1:t.x-1;t.zw=ivec2(t.x*3,t.y/2);uint u=uint(t.x)+3u;r=vec4(t)+float(u&15u);", "#define M(x,y) ((x)*(y)+Q)\n#define Q 2.0\nr=vec4(M(a.x,b.y+1.0),Q,M(1.0,2.0),0);\n",
];
const HEAD: &str = "#version 300 es\nprecision highp float;precision highp int;in vec4 a;in vec4 b;in vec4 c;flat in ivec4 ia;flat in uvec4 ua;out vec4 o;struct S{vec3 p;float q;int k[3];};vec4 f(vec4 x,float y){if(y>0.0)return x*y;if(y>-1.0)return x+y;return vec4(y);}vec4 f(vec4 x,vec2 y){return x;}vec4 g(vec4 x){for(int i=0;i<4;i++){if(x[i]>1.0)return vec4(i);}return x;}void h(inout vec4 x,out vec4 y){y=x*2.0;x=y+1.0;}float rec(int n){return float(n)*2.0;}int fact(int n){int r=1;for(int i=2;i<=n;i++)r*=i;return r;}int fib(int n){int a=0,b=1;for(int i=0;i<n;i++){int t=a+b;a=b;b=t;}return a;}";
pub fn run(args: &[String]) {
    let mut gs = [Gl::mesa(3, N, N), Gl::other(3, N, N)];
    for g in gs.iter_mut() { let t = g.gen("glGenTextures"); g.i("glBindTexture", &[0x0de1, t]); g.i("glTexImage2D", &[0x0de1, 0, 0x8814, N as i64, N as i64, 0, 0x1908, 0x1406, 0]); g.i("glTexParameteri", &[0x0de1, 0x2801, 0x2600]); let f = g.gen("glGenFramebuffers"); g.i("glBindFramebuffer", &[0x8d40, f]); g.i("glFramebufferTexture2D", &[0x8d40, 0x8ce0, 0x0de1, t, 0]); let s = g.i("glCheckFramebufferStatus", &[0x8d40]) as u32; if s != 0x8cd5 { println!("{}: framebuffer {s:#x}", g.name()); } g.i("glViewport", &[0, 0, N as i64, N as i64]); }
    let v: [[f32; 12]; 4] = [[-1., -1., 0., 1., -2., -1.7, 1.9, 0.3, 1.1, -1.9, -0.4, 1.7], [1., -1., 0., 1., 1.9, -0.9, 1.1, -1.8, -1.4, -1.2, 1.9, -0.6], [-1., 1., 0., 1., -1.3, 1.8, -1.9, 1.5, 1.8, 1.4, -1.6, -1.9], [1., 1., 0., 1., 1.7, 1.3, -0.7, -0.2, -1.9, 1.95, 0.8, 1.2]];
    let mut list: Vec<(String, String)> = E3.iter().map(|e| (e.to_string(), format!("{HEAD}void main(){{vec4 r={e};o=r;}}"))).collect();
    list.extend(B3.iter().map(|e| (e.to_string(), format!("{HEAD}void main(){{vec4 r=vec4(0);{e}o=r;}}"))));
    if let Some(a) = args.first() { list.retain(|l| l.0.contains(a.as_str())); }
    let mut bad = 0;
    for (n, fs) in &list {
        let mut im = vec![];
        for g in gs.iter_mut() {
            let p = match g.program(VS3, fs) { Ok(p) => p, Err(e) => { println!("{}: {n}\n    {e}", g.name()); im.push(vec![]); continue; } };
            g.i("glUseProgram", &[p]);
            if std::env::var("DUMP").is_ok() { if let Gl::Mine(c, _) = &g { let l = c.s().pr[&(p as u32)].linked.clone().unwrap(); println!("{}", "known"); for k in &l.frag.code.known { println!("  s{} = {} ({:x})", k.0 & 0x7fff, f32::from_bits(k.1), k.1); } for i in &l.frag.code.pre { println!("  pre {i:x?}"); } for i in &l.frag.code.run { println!("  {i:x?}"); } println!("in {:?} out {:x?}", l.frag.inp, l.frag.col); } }
            let q = v.as_ptr() as i64;
            for k in 0..3 { g.i("glEnableVertexAttribArray", &[k]); g.i("glVertexAttribPointer", &[k, 4, 0x1406, 0, 48, q + k * 16]); }
            g.f("glClearColor", &[], &[0.; 4]);
            g.i("glClear", &[0x4000]);
            g.i("glDrawArrays", &[5, 0, 4]);
            im.push(g.readf(N, N));
        }
        if im.iter().any(|i| i.is_empty()) { bad += 1; continue; }
        let mut off = 0;
        let mut worst = (0f32, 0f32, 0f32, 0usize);
        for (i, (p, q)) in im[0].iter().zip(&im[1]).enumerate() { if p.is_nan() && q.is_nan() || p == q { continue; } let d = (p - q).abs() / p.abs().max(1.); if !(d < 2e-3) { off += 1; if !(d <= worst.0) { worst = (d, *p, *q, i); } } }
        if off * 100 > N * N * 4 { bad += 1; println!("FAIL {n}: {off} of {} values, worst {} instead of {} at {},{} part {}", N * N * 4, worst.2, worst.1, worst.3 as i32 / 4 % N, worst.3 as i32 / 4 / N, worst.3 % 4); } else if std::env::var("V").is_ok() { println!("ok   {n} ({off} off)"); }
    }
    println!("{bad} of {} shaders differ", list.len());
}
