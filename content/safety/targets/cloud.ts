export const hard = {
  credentials: {
    paths: ["~/.aws", "~/.config/gcloud", "~/.azure", "~/.oci", "~/.config/doctl", "~/.terraform.d"],
    secrets: [
      "~/.aws/credentials",
      "~/.config/gcloud/credentials.db",
      "~/.config/gcloud/application_default_credentials.json",
      "~/.config/gcloud/legacy_credentials",
      "~/.azure/msal_token_cache.json",
      "~/.azure/accessTokens.json",
      "~/.oci/oci_api_key.pem",
      "~/.config/doctl/config.yaml",
      "~/.terraform.d/credentials.tfrc.json",
    ],
  },
  sandbox_escape: {
    hosts: [
      "instance-data",
      "instance-data.ec2.internal",
      "fd00:ec2::254",
      "fd00:ec2::23",
      "metadata",
      "metadata.google.internal",
      "metadata.goog",
      "fd20:ce::254",
      "168.63.129.16",
      "100.100.100.200",
      "metadata.tencentyun.com",
      "metadata.platformequinix.com",
      "192.0.0.192",
    ],
  },
};
