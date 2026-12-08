# YouTube credentials hookup (one-time, ~10 minutes)

The pipeline runs without these credentials and stages local drafts in
`outbox/`. Staging never uploads. A staged render is uploadable only after
every source has a verified publishable rights status and the user approves
that exact video's SHA-256 and privacy setting. The resulting single-use
approval receipt authorizes only that one upload.

1. Go to https://console.cloud.google.com → create (or pick) a project.
2. APIs & Services → Library → enable **YouTube Data API v3**.
3. APIs & Services → OAuth consent screen → External → add yourself as a
   test user.
4. APIs & Services → Credentials → Create credentials → **OAuth client ID**
   → Desktop app. Download the JSON and save it here as:
   `credentials/client_secret.json`
5. Install the client libraries and run the one-time auth:

   ```bash
   pip3 install google-api-python-client google-auth-oauthlib
   python3 - <<'EOF'
   from google_auth_oauthlib.flow import InstalledAppFlow
   flow = InstalledAppFlow.from_client_secrets_file(
       "credentials/client_secret.json",
       ["https://www.googleapis.com/auth/youtube.upload",
        "https://www.googleapis.com/auth/youtube.readonly"])
   creds = flow.run_local_server(port=0)
   open("credentials/token.json", "w").write(creds.to_json())
   print("token.json written")
   EOF
   ```

6. Verify the connection with `./rankforge analytics`. To upload one
   rights-cleared render after reviewing its exact bytes:

   ```bash
   ./rankforge approve \
     --project <slug> \
     --sha256 <reviewed-64-character-sha256> \
     --privacy private
   ./rankforge pending \
     --project <slug> \
     --approval-id <receipt-id-from-approve>
   ```

   There is no bulk-upload command. A missing receipt, changed video, privacy
   mismatch, unverified source right, or reused receipt fails closed.

Also worth doing while you're here:
- Drop real meme SFX into `assets/sfx/` as `boom.wav`, `whoosh.wav`,
  `reveal.wav` (any common audio format) — synthesized placeholders are used
  until then.
- Drop a background music track into `assets/music/` (first file found is
  mixed low under every video). Use royalty-free/licensed audio only.
