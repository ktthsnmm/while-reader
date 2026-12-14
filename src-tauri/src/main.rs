// 发布版不要额外的控制台窗口（Windows）；macOS 上没有影响
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    while_reader_lib::run();
}
