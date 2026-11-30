# writan-report

Receives a rendering report only after someone uses **File → This Document Looks Wrong…**, inspects the preview, and chooses **Send report**. The body is one zip with the current document file, the screenshot shown in that dialog, and a small `report.json` metadata file. Anonymous usage analytics never use this service and never include documents.

The worker stores each zip as a private R2 object in `writan-render-reports`, capped at 45 MB. Posts are rate limited by source IP (10 an hour). IPs are used only for that in-memory rate limiting and aren't written into report metadata.

## Deploying

```sh
cd worker/writan-report
npx wrangler r2 bucket create writan-render-reports
npx wrangler secret put ADMIN_TOKEN
npx wrangler deploy
```

`ADMIN_TOKEN` protects the maintainer endpoints. Without it only uploads and `/health` answer:

```sh
curl -H "Authorization: Bearer $TOKEN" https://writan-report.floral-bird-5f7a.workers.dev/reports
curl -H "Authorization: Bearer $TOKEN" -o report.zip https://writan-report.floral-bird-5f7a.workers.dev/reports/<id>
curl -X DELETE -H "Authorization: Bearer $TOKEN" https://writan-report.floral-bird-5f7a.workers.dev/reports/<id>
```

A scheduled run deletes objects 30 days after upload; a report can be deleted sooner with the endpoint above.
