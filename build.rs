use std::env;

fn main() {
    let scene = "ios/apple-src/InvitationScene.m";
    println!("cargo:rerun-if-changed={scene}");
    if env::var("CARGO_CFG_TARGET_OS").unwrap() == "ios" {
        cc::Build::new().file(scene).flag("-fobjc-arc").flag("-fblocks")
            .compile("coconut_invitation");
        println!("cargo:rustc-link-lib=framework=UIKit");
        println!("cargo:rustc-link-lib=framework=Foundation");
    }
}
