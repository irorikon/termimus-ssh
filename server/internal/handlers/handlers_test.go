package handlers

import (
	"bytes"
	"encoding/base64"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"testing"

	"github.com/termimus/termimus-server/internal/config"
	"github.com/termimus/termimus-server/internal/db"
	"github.com/termimus/termimus-server/internal/hub"
)

// The relay must treat the encrypted bundle as opaque: whatever the client
// encrypts inside it (hosts, snippet packages, nested packages, deletion
// tombstones, ...) must be stored and returned byte-for-byte.
func TestEncryptedBundleWithSnippetPackagesRoundTrips(t *testing.T) {
	database, err := db.Open(filepath.Join(t.TempDir(), "sync.db"))
	if err != nil {
		t.Fatalf("open db: %v", err)
	}
	defer database.Close()

	h := New(&config.Config{}, database, hub.New())

	plaintext := `{"snippet_folders":[{"id":"pkg-1","name":"Deploy","parent_id":"pkg-root"}],` +
		`"snippets":[{"id":"s1","folder_id":"pkg-1"}],` +
		`"tombstones":[{"entity_type":"snippet_folder","entity_id":"pkg-old"}]}`
	envelopeBytes, err := json.Marshal(map[string]interface{}{
		"format_version": 2,
		"encrypted":      true,
		"salt":           base64.StdEncoding.EncodeToString([]byte("salt")),
		"nonce":          base64.StdEncoding.EncodeToString([]byte("nonce")),
		"ciphertext":     base64.StdEncoding.EncodeToString([]byte(plaintext)),
	})
	if err != nil {
		t.Fatalf("marshal envelope: %v", err)
	}
	envelope := string(envelopeBytes)

	body, err := json.Marshal(map[string]string{
		"device_id":      "device-a",
		"device_name":    "Test Laptop",
		"encrypted_blob": envelope,
	})
	if err != nil {
		t.Fatalf("marshal request: %v", err)
	}

	postRec := httptest.NewRecorder()
	h.PostBundle(postRec, httptest.NewRequest(http.MethodPost, "/api/v1/sync/bundle", bytes.NewReader(body)))
	if postRec.Code != http.StatusOK {
		t.Fatalf("POST status = %d, body = %s", postRec.Code, postRec.Body.String())
	}
	var posted struct {
		Success bool  `json:"success"`
		Version int64 `json:"version"`
	}
	if err := json.Unmarshal(postRec.Body.Bytes(), &posted); err != nil {
		t.Fatalf("decode POST response: %v", err)
	}
	if !posted.Success || posted.Version != 1 {
		t.Fatalf("POST response = %+v, want success at revision 1", posted)
	}

	getRec := httptest.NewRecorder()
	h.GetBundle(getRec, httptest.NewRequest(http.MethodGet, "/api/v1/sync/bundle", nil))
	if getRec.Code != http.StatusOK {
		t.Fatalf("GET status = %d, body = %s", getRec.Code, getRec.Body.String())
	}
	var fetched struct {
		Version       int64  `json:"version"`
		EncryptedBlob string `json:"encrypted_blob"`
	}
	if err := json.Unmarshal(getRec.Body.Bytes(), &fetched); err != nil {
		t.Fatalf("decode GET response: %v", err)
	}
	if fetched.Version != posted.Version {
		t.Fatalf("GET version = %d, want %d", fetched.Version, posted.Version)
	}
	if fetched.EncryptedBlob != envelope {
		t.Fatalf("relay altered the encrypted payload:\n got: %s\nwant: %s", fetched.EncryptedBlob, envelope)
	}
}
