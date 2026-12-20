fn main() {
    let params: snow::params::NoiseParams = "Noise_XX_25519_ChaChaPoly_BLAKE2s".parse().unwrap();
    let init_static = snow::Builder::new(params.clone()).generate_keypair().unwrap();
    let resp_static = snow::Builder::new(params.clone()).generate_keypair().unwrap();
    println!(
        "keypair lens: priv={} pub={}",
        init_static.private.len(),
        init_static.public.len()
    );

    let mut initiator = snow::Builder::new(params.clone())
        .local_private_key(&init_static.private)
        .unwrap()
        .build_initiator()
        .unwrap();
    let mut responder = snow::Builder::new(params.clone())
        .local_private_key(&resp_static.private)
        .unwrap()
        .build_responder()
        .unwrap();
    let mut buf = vec![0u8; 65535];
    let mut payload = vec![0u8; 65535];

    // -> e
    let n1 = initiator.write_message(&[], &mut buf).unwrap();
    println!("msg1 initiator->responder: {n1} bytes");
    responder.read_message(&buf[..n1], &mut payload).unwrap();
    println!("responder remote_static after msg1: {:?}", responder.get_remote_static().map(|s| s.len()));

    // <- e, ee, s, es
    let n2 = responder.write_message(&[], &mut buf).unwrap();
    println!("msg2 responder->initiator: {n2} bytes");
    initiator.read_message(&buf[..n2], &mut payload).unwrap();
    let rs = initiator.get_remote_static().unwrap();
    println!(
        "initiator remote_static after msg2: len={} matches_responder_pub={}",
        rs.len(),
        rs == resp_static.public.as_slice()
    );

    // -> s, se
    let n3 = initiator.write_message(&[], &mut buf).unwrap();
    println!("msg3 initiator->responder: {n3} bytes");
    responder.read_message(&buf[..n3], &mut payload).unwrap();
    let rs2 = responder.get_remote_static().unwrap();
    println!(
        "responder remote_static after msg3: len={} matches_initiator_pub={}",
        rs2.len(),
        rs2 == init_static.public.as_slice()
    );
    println!("handshake hashes equal: {}", initiator.get_handshake_hash() == responder.get_handshake_hash());

    let mut it = initiator.into_transport_mode().unwrap();
    let mut rt = responder.into_transport_mode().unwrap();

    let n = it.write_message(b"hello", &mut buf).unwrap();
    let m = rt.read_message(&buf[..n], &mut payload).unwrap();
    println!("transport hello: ciphertext={n} plaintext={m} equal={}", &payload[..m] == b"hello");

    // Max plaintext size for a transport message.
    let big = vec![0u8; 65519];
    let r = it.write_message(&big, &mut buf);
    println!("write 65519-byte plaintext: {:?}", r.map(|n| n));
    let r2 = it.write_message(&vec![0u8; 65520], &mut buf);
    println!("write 65520-byte plaintext: {:?}", r2.map(|n| n));

    // Empty AD vs wrong AD
    let n = it.write_message_with_additional_data(b"ad", b"x", &mut buf).unwrap();
    let wrong = rt.read_message_with_additional_data(b"bad", &buf[..n], &mut payload);
    println!("read with wrong AD: {wrong:?}");
}
