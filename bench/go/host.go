package main

import (
	"crypto"
	"crypto/ecdsa"
	"crypto/ed25519"
	"crypto/elliptic"
	"crypto/mldsa"
	"crypto/rand"
	"crypto/rsa"
	"crypto/sha256"
	"crypto/sha512"
	"fmt"
	"testing"

	"github.com/decred/dcrd/dcrec/secp256k1/v4"
	decdsa "github.com/decred/dcrd/dcrec/secp256k1/v4/ecdsa"
)

type hostCase struct {
	name   string
	keygen func() // nil skips keygen timing
	sign   func(msg []byte) []byte
	verify func(msg, sig []byte) bool
	pkLen  int
}

func must[T any](v T, err error) T {
	if err != nil {
		panic(err)
	}
	return v
}

func ecdsaCase(name string, c elliptic.Curve, h func([]byte) []byte) hostCase {
	k := must(ecdsa.GenerateKey(c, rand.Reader))
	pk := must(k.PublicKey.Bytes())
	return hostCase{name: name,
		keygen: func() { must(ecdsa.GenerateKey(c, rand.Reader)) },
		sign:   func(m []byte) []byte { return must(ecdsa.SignASN1(rand.Reader, k, h(m))) },
		verify: func(m, s []byte) bool {
			return ecdsa.VerifyASN1(must(ecdsa.ParseUncompressedPublicKey(c, pk)), h(m), s)
		},
		pkLen: len(pk)}
}

func mldsaCase(p mldsa.Parameters) hostCase {
	k := must(mldsa.GenerateKey(p))
	pk := k.PublicKey().Bytes()
	return hostCase{name: p.String(),
		keygen: func() { must(mldsa.GenerateKey(p)) },
		sign:   func(m []byte) []byte { return must(k.SignDeterministic(m, nil)) },
		verify: func(m, s []byte) bool { return mldsa.Verify(must(mldsa.NewPublicKey(p, pk)), m, s, nil) == nil },
		pkLen:  len(pk)}
}

func digest(h crypto.Hash, m []byte) []byte {
	hh := h.New()
	hh.Write(m)
	return hh.Sum(nil)
}

// runHost prints CSV timings over 64 distinct 4 KiB messages; ML-DSA signing
// cost varies per message (rejection sampling), so a single message misleads.
func runHost() {
	msgs := make([][]byte, 64)
	for i := range msgs {
		msgs[i] = make([]byte, 4096)
		rand.Read(msgs[i])
	}
	s256 := func(m []byte) []byte { d := sha256.Sum256(m); return d[:] }
	s384 := func(m []byte) []byte { d := sha512.Sum384(m); return d[:] }
	s512 := func(m []byte) []byte { d := sha512.Sum512(m); return d[:] }

	k1 := must(secp256k1.GeneratePrivateKey())
	k1pub := k1.PubKey().SerializeUncompressed()
	edPub, edPriv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		panic(err)
	}
	rsaKey := must(rsa.GenerateKey(rand.Reader, 2048))
	pss := &rsa.PSSOptions{SaltLength: rsa.PSSSaltLengthEqualsHash, Hash: crypto.SHA256}
	cases := []hostCase{
		{name: "ES256K (decred)",
			keygen: func() { must(secp256k1.GeneratePrivateKey()).PubKey() },
			sign:   func(m []byte) []byte { return decdsa.Sign(k1, s256(m)).Serialize() },
			verify: func(m, s []byte) bool {
				return must(decdsa.ParseDERSignature(s)).Verify(s256(m), must(secp256k1.ParsePubKey(k1pub)))
			},
			pkLen: len(k1pub)},
		ecdsaCase("ES256", elliptic.P256(), s256),
		ecdsaCase("ES384", elliptic.P384(), s384),
		ecdsaCase("ES512", elliptic.P521(), s512),
		{name: "Ed25519",
			keygen: func() { ed25519.GenerateKey(rand.Reader) },
			sign:   func(m []byte) []byte { return ed25519.Sign(edPriv, m) },
			verify: func(m, s []byte) bool { return ed25519.Verify(edPub, m, s) },
			pkLen:  len(edPub)},
		{name: "PS256",
			sign: func(m []byte) []byte {
				return must(rsa.SignPSS(rand.Reader, rsaKey, crypto.SHA256, digest(crypto.SHA256, m), pss))
			},
			verify: func(m, s []byte) bool {
				return rsa.VerifyPSS(&rsaKey.PublicKey, crypto.SHA256, digest(crypto.SHA256, m), s, pss) == nil
			},
			pkLen: rsaKey.Size()},
		mldsaCase(mldsa.MLDSA44()),
		mldsaCase(mldsa.MLDSA65()),
		mldsaCase(mldsa.MLDSA87()),
	}
	us := func(r testing.BenchmarkResult) string { return fmt.Sprintf("%.1f", float64(r.NsPerOp())/1e3) }
	fmt.Println("alg,pk_bytes,sig_bytes,keygen_us,sign_us,verify_us")
	for _, c := range cases {
		sigs := make([][]byte, 8)
		for i := range sigs {
			if sigs[i] = c.sign(msgs[i]); !c.verify(msgs[i], sigs[i]) {
				panic(c.name + ": verify failed")
			}
		}
		kg := ""
		if c.keygen != nil {
			kg = us(testing.Benchmark(func(b *testing.B) {
				for b.Loop() {
					c.keygen()
				}
			}))
		}
		s := testing.Benchmark(func(b *testing.B) {
			for i := 0; b.Loop(); i++ {
				c.sign(msgs[i%len(msgs)])
			}
		})
		v := testing.Benchmark(func(b *testing.B) {
			for i := 0; b.Loop(); i++ {
				c.verify(msgs[i%len(sigs)], sigs[i%len(sigs)])
			}
		})
		fmt.Printf("%s,%d,%d,%s,%s,%s\n", c.name, c.pkLen, len(sigs[0]), kg, us(s), us(v))
	}
}
