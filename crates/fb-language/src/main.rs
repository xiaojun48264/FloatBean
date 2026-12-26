fn main() {
    // stdout is reserved for binary protocol frames. Diagnostics belong on stderr.
    let _handshake = fb_wire::FrameHeader::new(0);
}
