package muxl_test

import (
	"bytes"
	"context"
	"crypto"
	"crypto/mldsa"
	"crypto/rand"
	"crypto/sha1"
	"crypto/x509"
	"crypto/x509/pkix"
	"encoding/json"
	"encoding/pem"
	"math/big"
	"testing"
	"time"

	muxl "github.com/streamplace/muxl/go"
)

type opaqueMLDSASigner struct{ crypto.Signer }

func TestMLDSASignerAdapter(t *testing.T) {
	key, err := mldsa.GenerateKey(mldsa.MLDSA65())
	if err != nil {
		t.Fatal(err)
	}
	message := []byte("pure ML-DSA provenance")
	callback := muxl.SignerToCallback(key, 0)
	sig, err := callback(message)
	if err != nil {
		t.Fatal(err)
	}
	again, err := callback(message)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(sig, again) {
		t.Fatal("in-memory ML-DSA signatures must be deterministic")
	}
	if err := mldsa.Verify(key.PublicKey(), message, sig, &mldsa.Options{}); err != nil {
		t.Fatalf("verify unhashed message with empty context: %v", err)
	}
	if err := mldsa.Verify(key.PublicKey(), []byte("tampered"), sig, nil); err == nil {
		t.Fatal("tampered message verified")
	}
	sig, err = muxl.SignerToCallback(opaqueMLDSASigner{key}, 0)(message)
	if err != nil {
		t.Fatal(err)
	}
	if err := mldsa.Verify(key.PublicKey(), message, sig, nil); err != nil {
		t.Fatalf("opaque crypto.Signer must receive the unhashed message: %v", err)
	}
}

func TestMLDSASignSegment(t *testing.T) {
	eng := newEngine(t)
	key, err := mldsa.GenerateKey(mldsa.MLDSA65())
	if err != nil {
		t.Fatal(err)
	}
	keyID := sha1.Sum(key.PublicKey().Bytes())
	template := &x509.Certificate{
		SerialNumber: big.NewInt(1),
		Subject: pkix.Name{CommonName: "did:plc:mldsatest", Organization: []string{"Streamplace"}},
		NotBefore: time.Now().Add(-time.Hour),
		NotAfter: time.Now().Add(24 * time.Hour),
		KeyUsage: x509.KeyUsageDigitalSignature,
		ExtKeyUsage: []x509.ExtKeyUsage{x509.ExtKeyUsageEmailProtection},
		BasicConstraintsValid: true,
		SubjectKeyId: keyID[:],
		AuthorityKeyId: keyID[:],
	}
	der, err := x509.CreateCertificate(rand.Reader, template, template, key.PublicKey(), key)
	if err != nil {
		t.Fatal(err)
	}
	keyDER, err := x509.MarshalPKCS8PrivateKey(key)
	if err != nil {
		t.Fatal(err)
	}
	certPEM := pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: der})
	keyPEM := pem.EncodeToMemory(&pem.Block{Type: "PRIVATE KEY", Bytes: keyDER})
	frag := readFile(t, fixtureFmp4)
	for _, host := range []bool{false, true} {
		name := "PEM-in-wasm"
		if host {
			name = "host-callback"
		}
		t.Run(name, func(t *testing.T) {
			in := signerInput(t)
			in.Alg = "mldsa65"
			in.CertPEM = certPEM
			if host {
				in.KeyPEM = nil
				in.Sign = muxl.SignerToCallback(key, 0)
			} else {
				in.KeyPEM = keyPEM
			}
			events, err := collectEvents(func(events chan<- *muxl.Event) error {
				return eng.SignSegment(context.Background(), bytes.NewReader(frag), in, nil, nil, events)
			})
			if err != nil {
				t.Fatalf("SignSegment: %v", err)
			}
			segment := firstTrackBytes(events, "signed-segment")
			if len(segment) == 0 {
				t.Fatal("no signed segment")
			}
			out, err := eng.Verify(context.Background(), bytes.NewReader(segment))
			if err != nil {
				t.Fatalf("Verify: %v", err)
			}
			var doc struct {
				Segments []struct {
					ValidationState string `json:"validation_state"`
					ValidationResults struct {
						ActiveManifest struct {
							Failure []json.RawMessage `json:"failure"`
						} `json:"activeManifest"`
					} `json:"validation_results"`
				} `json:"segments"`
			}
			if err := json.Unmarshal([]byte(out), &doc); err != nil {
				t.Fatal(err)
			}
			if len(doc.Segments) != 1 {
				t.Fatalf("expected one verified track: %s", out)
			}
			for _, seg := range doc.Segments {
				if seg.ValidationState == "Invalid" || len(seg.ValidationResults.ActiveManifest.Failure) != 0 {
					t.Fatalf("ML-DSA validation failed: %s", out)
				}
			}
		})
	}
}
