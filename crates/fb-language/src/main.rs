fn main() {
    let header = fb_wire::FrameHeader::new(0);
    println!("fb-language protocol {}", header.version);
}
