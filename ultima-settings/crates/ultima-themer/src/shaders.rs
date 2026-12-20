//! Niri / Smithay / `cosmic-comp` compatible GLSL ES 3.00 animation shaders
//! for window close/open transitions, including Window Fire Close.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ShaderPresetId {
    None,
    WindowFireClose,
    FrostedScaleFade,
    AeroGlassGenie,
}

impl ShaderPresetId {
    pub const ALL: &'static [ShaderPresetId] = &[
        ShaderPresetId::None,
        ShaderPresetId::WindowFireClose,
        ShaderPresetId::FrostedScaleFade,
        ShaderPresetId::AeroGlassGenie,
    ];

    pub fn id(self) -> &'static str {
        match self {
            ShaderPresetId::None => "none",
            ShaderPresetId::WindowFireClose => "window-fire-close",
            ShaderPresetId::FrostedScaleFade => "frosted-scale-fade",
            ShaderPresetId::AeroGlassGenie => "aero-glass-genie",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            ShaderPresetId::None => "None (Instant / Default)",
            ShaderPresetId::WindowFireClose => "Window Fire Close (Burn & Embers)",
            ShaderPresetId::FrostedScaleFade => "Frosted Scale Fade",
            ShaderPresetId::AeroGlassGenie => "Aero Glass Genie",
        }
    }

    pub fn from_id(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "none" | "off" | "default" => Some(ShaderPresetId::None),
            "window-fire-close" | "fire" | "fire-close" => Some(ShaderPresetId::WindowFireClose),
            "frosted-scale-fade" | "scale-fade" | "fade" => Some(ShaderPresetId::FrostedScaleFade),
            "aero-glass-genie" | "genie" | "aero-genie" => Some(ShaderPresetId::AeroGlassGenie),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShaderPresetSpec {
    pub id: ShaderPresetId,
    pub name: String,
    pub description: String,
    pub event_hook: String,
    pub duration_ms: u32,
    pub filename: String,
    pub glsl_source: String,
}

pub const WINDOW_FIRE_CLOSE_GLSL: &str = r#"#version 300 es
precision highp float;

// Niri / Smithay / cosmic-comp compatible window-close burn shader.
uniform sampler2D u_tex;
uniform float u_progress;
uniform vec2 u_size;
uniform float u_time;
uniform float u_random_seed;

in vec2 v_coords;
out vec4 fragColor;

float hash21(vec2 p) {
    p = fract(p * vec2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}

float valueNoise(vec2 p) {
    vec2 i = floor(p);
    vec2 f = fract(p);
    vec2 u = f * f * (3.0 - 2.0 * f);
    float a = hash21(i);
    float b = hash21(i + vec2(1.0, 0.0));
    float c = hash21(i + vec2(0.0, 1.0));
    float d = hash21(i + vec2(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

float fbm(vec2 p) {
    float value = 0.0;
    float amp = 0.5;
    for (int i = 0; i < 4; i++) {
        value += amp * valueNoise(p);
        p *= 2.03;
        amp *= 0.5;
    }
    return value;
}

void main() {
    float p = clamp(u_progress, 0.0, 1.0);
    vec2 uv = v_coords;
    vec4 base = texture(u_tex, uv);

    // Rising procedural flame front dissolving bottom-to-top.
    vec2 noiseCoord = vec2(uv.x * 6.5 + u_random_seed * 13.7, uv.y * 4.5 - u_time * 1.6);
    float flameNoise = fbm(noiseCoord);
    float burnLine = (1.0 - uv.y) * 0.85 + flameNoise * 0.45;
    float threshold = p * 1.38;

    float delta = burnLine - threshold;
    if (delta < -0.02) {
        fragColor = vec4(0.0);
        return;
    }

    // Ember glow band along the burn edge (#D4A853 gold -> orange -> crimson).
    float edgeMask = 1.0 - smoothstep(0.0, 0.16, delta);
    vec3 gold = vec3(0.831, 0.659, 0.325);
    vec3 orange = vec3(1.0, 0.42, 0.08);
    vec3 crimson = vec3(0.62, 0.08, 0.02);
    vec3 emberColor = mix(crimson, mix(orange, gold, smoothstep(0.0, 0.12, delta)), flameNoise);

    // Heat shimmer near active burn line.
    float alpha = smoothstep(-0.02, 0.03, delta) * base.a;
    vec3 lit = mix(base.rgb, emberColor * 1.35, edgeMask * 0.92);
    fragColor = vec4(lit, alpha);
}
"#;

pub const FROSTED_SCALE_FADE_GLSL: &str = r#"#version 300 es
precision highp float;

// Smooth cubic ease-out frosted radial dissolve for window close transitions.
uniform sampler2D u_tex;
uniform float u_progress;
uniform vec2 u_size;
uniform float u_time;
uniform float u_random_seed;

in vec2 v_coords;
out vec4 fragColor;

float easeOutCubic(float t) {
    float inv = 1.0 - t;
    return 1.0 - inv * inv * inv;
}

void main() {
    float p = easeOutCubic(clamp(u_progress, 0.0, 1.0));
    float scale = mix(1.0, 0.88, p);
    vec2 centered = (v_coords - 0.5) / scale + 0.5;

    if (centered.x < 0.0 || centered.x > 1.0 || centered.y < 0.0 || centered.y > 1.0) {
        fragColor = vec4(0.0);
        return;
    }

    vec2 aspect = vec2(u_size.x / max(u_size.y, 1.0), 1.0);
    float radial = length((centered - 0.5) * aspect);
    float dissolve = smoothstep(p * 0.95 - 0.25, p * 0.95 + 0.05, 1.0 - radial);

    vec2 texel = (1.5 * p) / max(u_size, vec2(1.0));
    vec4 s0 = texture(u_tex, centered);
    vec4 s1 = texture(u_tex, centered + vec2(texel.x, 0.0));
    vec4 s2 = texture(u_tex, centered - vec2(texel.x, 0.0));
    vec4 s3 = texture(u_tex, centered + vec2(0.0, texel.y));
    vec4 s4 = texture(u_tex, centered - vec2(0.0, texel.y));
    vec4 blurred = (s0 * 2.0 + s1 + s2 + s3 + s4) / 6.0;

    float alpha = blurred.a * (1.0 - p) * mix(1.0, dissolve, 0.45);
    fragColor = vec4(blurred.rgb, alpha);
}
"#;

pub const AERO_GLASS_GENIE_GLSL: &str = r#"#version 300 es
precision highp float;

// Cubic-bezier funnel pinch toward bottom panel with translucent glass specular sheen.
uniform sampler2D u_tex;
uniform float u_progress;
uniform vec2 u_size;
uniform float u_time;
uniform float u_random_seed;

in vec2 v_coords;
out vec4 fragColor;

void main() {
    float p = clamp(u_progress, 0.0, 1.0);
    float ease = p * p * (3.0 - 2.0 * p);

    // Pinch width more aggressively near the top as window collapses downward.
    float verticalCurve = 1.0 - v_coords.y;
    float pinch = mix(1.0, 0.14, ease * (0.35 + 0.65 * verticalCurve));
    float yShift = v_coords.y - ease * 0.85;
    vec2 warped = vec2((v_coords.x - 0.5) / max(pinch, 0.08) + 0.5, yShift / max(1.0 - ease * 0.4, 0.1));

    if (warped.x < 0.0 || warped.x > 1.0 || warped.y < 0.0 || warped.y > 1.0) {
        fragColor = vec4(0.0);
        return;
    }

    vec4 base = texture(u_tex, warped);
    float sheenBand = smoothstep(0.08, 0.0, abs((warped.x + warped.y * 0.45) - (0.55 + ease * 0.4)));
    vec3 glassTint = vec3(0.76, 0.89, 1.0);
    vec3 color = mix(base.rgb, glassTint, sheenBand * ease * 0.45);
    float alpha = base.a * (1.0 - smoothstep(0.65, 1.0, p));

    fragColor = vec4(color, alpha);
}
"#;

pub fn get_shader_spec(id: ShaderPresetId) -> ShaderPresetSpec {
    match id {
        ShaderPresetId::None => ShaderPresetSpec {
            id,
            name: id.display_name().into(),
            description: "Disables custom compositor GLSL animation shaders.".into(),
            event_hook: "none".into(),
            duration_ms: 0,
            filename: String::new(),
            glsl_source: String::new(),
        },
        ShaderPresetId::WindowFireClose => ShaderPresetSpec {
            id,
            name: id.display_name().into(),
            description: "4-octave fBm procedural flame dissolve with warm gold-to-crimson ember rim.".into(),
            event_hook: "window_close".into(),
            duration_ms: 420,
            filename: "window-fire-close.glsl".into(),
            glsl_source: WINDOW_FIRE_CLOSE_GLSL.to_string(),
        },
        ShaderPresetId::FrostedScaleFade => ShaderPresetSpec {
            id,
            name: id.display_name().into(),
            description: "Cubic ease-out scale down with 5-tap frosted blur and radial alpha fade.".into(),
            event_hook: "window_close".into(),
            duration_ms: 220,
            filename: "frosted-scale-fade.glsl".into(),
            glsl_source: FROSTED_SCALE_FADE_GLSL.to_string(),
        },
        ShaderPresetId::AeroGlassGenie => ShaderPresetSpec {
            id,
            name: id.display_name().into(),
            description: "Funnel pinch toward the bottom panel with diagonal Aero glass specular sheen.".into(),
            event_hook: "window_close".into(),
            duration_ms: 280,
            filename: "aero-glass-genie.glsl".into(),
            glsl_source: AERO_GLASS_GENIE_GLSL.to_string(),
        },
    }
}

/// Static validator ensuring embedded or user-supplied shaders declare GLSL ES
/// 3.00, required uniforms, `void main()`, and balanced braces/parentheses.
pub fn validate_glsl_source(src: &str) -> Result<(), String> {
    let trimmed = src.trim();
    if trimmed.is_empty() {
        return Err("shader source is empty".into());
    }
    if !trimmed.contains("#version 300 es") {
        return Err("missing `#version 300 es` directive".into());
    }
    if !trimmed.contains("void main()") {
        return Err("missing `void main()` entrypoint".into());
    }
    for required in ["u_tex", "u_progress", "u_size"] {
        if !trimmed.contains(required) {
            return Err(format!("missing required uniform `{required}`"));
        }
    }

    let mut brace_depth: i32 = 0;
    let mut paren_depth: i32 = 0;
    for line in trimmed.lines() {
        let code = line.split("//").next().unwrap_or("");
        for ch in code.chars() {
            match ch {
                '{' => brace_depth += 1,
                '}' => {
                    brace_depth -= 1;
                    if brace_depth < 0 {
                        return Err("unmatched closing brace `}`".into());
                    }
                }
                '(' => paren_depth += 1,
                ')' => {
                    paren_depth -= 1;
                    if paren_depth < 0 {
                        return Err("unmatched closing parenthesis `)`".into());
                    }
                }
                _ => {}
            }
        }
    }
    if brace_depth != 0 {
        return Err(format!("unbalanced braces (depth={brace_depth})"));
    }
    if paren_depth != 0 {
        return Err(format!("unbalanced parentheses (depth={paren_depth})"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_non_none_glsl_shaders_pass_static_validation() {
        for &id in ShaderPresetId::ALL {
            let spec = get_shader_spec(id);
            if id == ShaderPresetId::None {
                assert!(spec.glsl_source.is_empty());
            } else {
                validate_glsl_source(&spec.glsl_source)
                    .unwrap_or_else(|e| panic!("Shader {} invalid: {e}", id.id()));
                assert!(spec.duration_ms > 0);
                assert!(spec.filename.ends_with(".glsl"));
            }
        }
    }

    #[test]
    fn rejects_malformed_shader_missing_uniform_or_brace() {
        assert!(validate_glsl_source("").is_err());
        assert!(validate_glsl_source("#version 300 es\nvoid main() {}").is_err());
        assert!(validate_glsl_source(
            "#version 300 es\nuniform sampler2D u_tex;\nuniform float u_progress;\nuniform vec2 u_size;\nvoid main() {"
        )
        .is_err());
    }
}
