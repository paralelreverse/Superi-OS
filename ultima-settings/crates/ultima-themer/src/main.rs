//! `ultima-themer` CLI — switch Phase 6 structural theme packs and GLSL shaders.

use ultima_themer::apply::{apply_pack, apply_shader, load_state, restore_ultima_default, ThemerPaths};
use ultima_themer::packs::{get_pack_spec, ThemePackId};
use ultima_themer::shaders::{get_shader_spec, ShaderPresetId};

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_themer=info")
        .init();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let paths = ThemerPaths::from_env();

    match args.first().map(String::as_str) {
        Some("list-packs") => {
            for &id in ThemePackId::ALL {
                let spec = get_pack_spec(id);
                println!("{}\t{}\t{}", id.id(), spec.name, spec.summary);
            }
        }
        Some("list-shaders") => {
            for &id in ShaderPresetId::ALL {
                let spec = get_shader_spec(id);
                println!("{}\t{}ms\t{}\t{}", id.id(), spec.duration_ms, spec.name, spec.description);
            }
        }
        Some("status") => {
            let state = load_state(&paths);
            println!("{}", serde_json::to_string_pretty(&state).unwrap_or_default());
        }
        Some("apply-pack") => {
            let Some(raw) = args.get(1) else {
                eprintln!("Usage: ultima-themer apply-pack <ultima-default|windows-aero|windows-xp-luna|fruitos-aqua>");
                std::process::exit(2);
            };
            let Some(pack) = ThemePackId::from_id(raw) else {
                eprintln!("Unknown theme pack: {raw}");
                std::process::exit(2);
            };
            match apply_pack(&paths, pack) {
                Ok(state) => println!("{}", serde_json::to_string_pretty(&state).unwrap_or_default()),
                Err(e) => {
                    eprintln!("Error applying pack: {e}");
                    std::process::exit(1);
                }
            }
        }
        Some("apply-shader") => {
            let Some(raw) = args.get(1) else {
                eprintln!("Usage: ultima-themer apply-shader <none|window-fire-close|frosted-scale-fade|aero-glass-genie>");
                std::process::exit(2);
            };
            let Some(shader) = ShaderPresetId::from_id(raw) else {
                eprintln!("Unknown shader preset: {raw}");
                std::process::exit(2);
            };
            match apply_shader(&paths, shader) {
                Ok(state) => println!("{}", serde_json::to_string_pretty(&state).unwrap_or_default()),
                Err(e) => {
                    eprintln!("Error applying shader: {e}");
                    std::process::exit(1);
                }
            }
        }
        Some("restore-default") => match restore_ultima_default(&paths) {
            Ok(state) => println!("{}", serde_json::to_string_pretty(&state).unwrap_or_default()),
            Err(e) => {
                eprintln!("Error restoring Ultima default: {e}");
                std::process::exit(1);
            }
        },
        Some("dump-shader") => {
            let Some(raw) = args.get(1) else {
                eprintln!("Usage: ultima-themer dump-shader <window-fire-close|frosted-scale-fade|aero-glass-genie>");
                std::process::exit(2);
            };
            let Some(shader) = ShaderPresetId::from_id(raw) else {
                eprintln!("Unknown shader preset: {raw}");
                std::process::exit(2);
            };
            print!("{}", get_shader_spec(shader).glsl_source);
        }
        _ => {
            eprintln!(
                "Usage: ultima-themer <list-packs|list-shaders|status|apply-pack|apply-shader|restore-default|dump-shader>"
            );
            std::process::exit(2);
        }
    }
}
