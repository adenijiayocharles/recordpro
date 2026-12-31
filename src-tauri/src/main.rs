// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if !recordpro_lib::answer_askpass() && !recordpro_lib::answer_mcp() {
        recordpro_lib::run()
    }
}
