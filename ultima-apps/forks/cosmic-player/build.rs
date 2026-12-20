use std::{env, fs, path::PathBuf};
use vergen::EmitBuilder;
use xdgen::{App, Context, FluentString};

fn main() {
    EmitBuilder::builder().git_sha(true).emit().unwrap();

    // Ultima: ship as org.ultima.Player with its own name strings (see ULTIMA.md).
    let id = "org.ultima.Player";
    let ctx = Context::new("i18n", env::var("CARGO_PKG_NAME").unwrap()).unwrap();
    let app = App::new(FluentString("ultima-xdg-name"))
        .comment(FluentString("ultima-xdg-comment"))
        .keywords(FluentString("ultima-xdg-keywords"));
    let output = PathBuf::from("target/xdgen");
    fs::create_dir_all(&output).unwrap();
    fs::write(
        output.join(format!("{}.desktop", id)),
        app.expand_desktop(format!("res/{}.desktop", id), &ctx)
            .unwrap(),
    )
    .unwrap();
    fs::write(
        output.join(format!("{}.metainfo.xml", id)),
        app.expand_metainfo(format!("res/{}.metainfo.xml", id), &ctx)
            .unwrap(),
    )
    .unwrap();
}
