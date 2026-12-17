fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=../../packaging/player2_npc.ico");
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../packaging/player2_npc.ico");
        res.set("ProductName", "Player 2 NPC");
        res.set("FileDescription", "Player 2 NPC — AI Teammate for Horizon");
        res.set("CompanyName", "builtbyshnk");
        res.set("LegalCopyright", "GPL-3.0-only");
        res.compile().expect("compile Windows resources");
    }
}
