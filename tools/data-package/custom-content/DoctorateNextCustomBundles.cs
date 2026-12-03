#if UNITY_EDITOR
using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Security.Cryptography;
using System.Text.RegularExpressions;
using UnityEditor;
using UnityEngine;

namespace DoctorateNext
{
    public static class CustomContentBundles
    {
        private const string BundleName = "dtnext-custom-content.bundle";
        private const BuildTarget Target = BuildTarget.StandaloneWindows64;
        private static readonly char[] InvalidPathCharacters = { '\\', ':', '*', '?', '"', '<', '>', '|' };
        private static readonly Regex WindowsDeviceName = new Regex(
            @"\A(?:CON(?:IN\$|OUT\$)?|PRN|AUX|NUL|(?:COM|LPT)[1-9¹²³]) *(?:\.|\z)",
            RegexOptions.IgnoreCase | RegexOptions.CultureInvariant);

        #pragma warning disable 0649 // Fields populated by JsonUtility.
        [Serializable]
        private sealed class Catalog
        {
            public int version;
            public CatalogAsset[] assets;
        }

        [Serializable]
        private sealed class CatalogAsset
        {
            public string kind;
            public string address;
            public string path;
            public long bytes;
            public string sha256;
        }
        #pragma warning restore 0649

        public static void Build()
        {
            string[] args = Environment.GetCommandLineArgs();
            string catalogPath = Path.GetFullPath(GetArgument(args, "-dtnCatalog"));
            string assetsPath = Path.GetFullPath(Application.dataPath);
            string outputPath = ValidateOutputPath(GetArgument(args, "-dtnBundleOutput"), assetsPath);
            List<CatalogAsset> assets = ReadCatalog(catalogPath);

            if (!BuildPipeline.IsBuildTargetSupported(BuildTargetGroup.Standalone, Target))
                throw new InvalidOperationException("Install Windows Build Support for this Unity Editor.");
            if (Application.isBatchMode && EditorUserBuildSettings.activeBuildTarget != Target)
                throw new InvalidOperationException("Start the Unity Editor with -buildTarget Win64.");

            string catalogDirectory = Path.GetDirectoryName(catalogPath);
            string tempAssetPath = CreateAssetFolder("Assets", "DoctorateNextBundleBuild_" + Guid.NewGuid().ToString("N"));
            bool built = false;
            try
            {
                var assetNames = new string[assets.Count];
                var addressableNames = new string[assets.Count];
                for (int i = 0; i < assets.Count; i++)
                {
                    CatalogAsset asset = assets[i];
                    byte[] data = ReadVerifiedSource(catalogDirectory, asset);
                    string folder = CreateAssetFolder(tempAssetPath, i.ToString(CultureInfo.InvariantCulture));
                    string extension = asset.kind == "level" ? ".json" : ".txt";
                    string fileName = Path.GetFileNameWithoutExtension(asset.path) + extension;
                    string assetName = folder + "/" + fileName;
                    string relativeFolder = folder.Substring("Assets/".Length).Replace('/', Path.DirectorySeparatorChar);
                    File.WriteAllBytes(Path.Combine(assetsPath, relativeFolder, fileName), data);
                    AssetDatabase.ImportAsset(assetName, ImportAssetOptions.ForceSynchronousImport);
                    if (AssetDatabase.LoadAssetAtPath<TextAsset>(assetName) == null)
                        throw new InvalidOperationException($"Unity could not import '{asset.path}' as a TextAsset.");

                    assetNames[i] = assetName;
                    addressableNames[i] = asset.address;
                }

                RequireMissingPath(outputPath);
                Directory.CreateDirectory(outputPath);
                var build = new AssetBundleBuild
                {
                    assetBundleName = BundleName,
                    assetNames = assetNames,
                    addressableNames = addressableNames,
                };
                AssetBundleManifest manifest = BuildPipeline.BuildAssetBundles(outputPath, new[] { build },
                    BuildAssetBundleOptions.ChunkBasedCompression | BuildAssetBundleOptions.StrictMode, Target);
                var bundle = new FileInfo(Path.Combine(outputPath, BundleName));
                if (manifest == null || !manifest.GetAllAssetBundles().Contains(BundleName, StringComparer.Ordinal)
                    || !bundle.Exists || bundle.Length == 0)
                    throw new IOException($"Unity did not produce the expected AssetBundle '{bundle.FullName}'.");

                built = true;
            }
            finally
            {
                if (!AssetDatabase.DeleteAsset(tempAssetPath))
                {
                    string message = $"Could not remove temporary Unity assets in '{tempAssetPath}'.";
                    if (built)
                        throw new IOException(message);
                    Debug.LogError(message);
                }
            }

            Debug.Log($"Built {assets.Count} custom TextAssets in '{Path.Combine(outputPath, BundleName)}'.");
        }

        private static List<CatalogAsset> ReadCatalog(string catalogPath)
        {
            Catalog catalog = JsonUtility.FromJson<Catalog>(File.ReadAllText(catalogPath));
            if (catalog == null || catalog.version != 1 || catalog.assets == null)
                throw new InvalidDataException("Expected a version 1 custom asset catalog with an assets array.");

            var addresses = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            var paths = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            var textAssets = new List<CatalogAsset>();
            foreach (CatalogAsset asset in catalog.assets)
            {
                if (asset == null)
                    throw new InvalidDataException("Asset catalog contains an empty entry.");
                ValidateRelativePath(asset.path, "asset path");
                ValidateRelativePath(asset.address, "asset address");
                if (!addresses.Add(asset.address) || !paths.Add(asset.path))
                    throw new InvalidDataException($"Duplicate asset address or path for '{asset.path}'.");
                if (asset.kind == "supplied")
                    continue;

                switch (asset.kind)
                {
                    case "level":
                        ValidateTextAsset(asset, "assets/levels/", "GameData/Levels/", ".json");
                        break;
                    case "story":
                        ValidateTextAsset(asset, "assets/stories/", "GameData/Story/", ".txt");
                        break;
                    default:
                        throw new InvalidDataException($"Unknown asset kind '{asset.kind}' for '{asset.path}'.");
                }
                textAssets.Add(asset);
            }

            if (textAssets.Count == 0)
                throw new InvalidDataException("The asset catalog does not contain any level or story TextAssets.");
            return textAssets;
        }

        private static void ValidateTextAsset(CatalogAsset asset, string pathPrefix, string addressPrefix, string extension)
        {
            if (!asset.path.StartsWith(pathPrefix, StringComparison.Ordinal)
                || !asset.path.EndsWith(extension, StringComparison.OrdinalIgnoreCase)
                || Path.GetFileNameWithoutExtension(asset.path).Length == 0
                || !asset.address.StartsWith(addressPrefix, StringComparison.Ordinal))
                throw new InvalidDataException($"Unexpected path or address for {asset.kind} asset '{asset.path}'.");
            if (asset.bytes < 0 || asset.sha256 == null || asset.sha256.Length != 64 || !asset.sha256.All(Uri.IsHexDigit))
                throw new InvalidDataException($"Invalid size or SHA-256 for '{asset.path}'.");
        }

        private static void ValidateRelativePath(string path, string description)
        {
            if (string.IsNullOrEmpty(path) || path.IndexOfAny(InvalidPathCharacters) >= 0 || path.Any(char.IsControl))
                throw new InvalidDataException($"Invalid {description} '{path}'.");
            foreach (string component in path.Split('/'))
            {
                if (component.Length == 0 || component.StartsWith(" ", StringComparison.Ordinal)
                    || component.EndsWith(".", StringComparison.Ordinal) || component.EndsWith(" ", StringComparison.Ordinal)
                    || WindowsDeviceName.IsMatch(component))
                    throw new InvalidDataException($"Invalid {description} '{path}'.");
            }
        }

        private static byte[] ReadVerifiedSource(string catalogDirectory, CatalogAsset asset)
        {
            string path = catalogDirectory;
            foreach (string component in asset.path.Split('/'))
            {
                path = Path.Combine(path, component);
                if ((File.GetAttributes(path) & FileAttributes.ReparsePoint) != 0)
                    throw new InvalidDataException($"Catalog asset '{asset.path}' traverses a symbolic link or junction.");
            }

            if (new FileInfo(path).Length != asset.bytes)
                throw new InvalidDataException($"Byte count mismatch for '{asset.path}'.");
            byte[] data = File.ReadAllBytes(path);
            using (SHA256 sha256 = SHA256.Create())
            {
                string digest = BitConverter.ToString(sha256.ComputeHash(data)).Replace("-", "");
                if (data.LongLength != asset.bytes || !digest.Equals(asset.sha256, StringComparison.OrdinalIgnoreCase))
                    throw new InvalidDataException($"Checksum mismatch for '{asset.path}'.");
            }
            return data;
        }

        private static string ValidateOutputPath(string argument, string assetsPath)
        {
            if (argument.StartsWith(@"\\?\", StringComparison.Ordinal) || argument.StartsWith(@"\\.\", StringComparison.Ordinal))
                throw new IOException("Specify a normal filesystem directory for -dtnBundleOutput.");
            string outputPath = Path.GetFullPath(argument);
            if (outputPath.Equals(Path.GetPathRoot(outputPath), StringComparison.OrdinalIgnoreCase))
                throw new IOException("The bundle output must be a new directory.");
            outputPath = outputPath.TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar);

            var parent = Directory.GetParent(outputPath);
            if (parent == null || !parent.Exists)
                throw new DirectoryNotFoundException("The parent of -dtnBundleOutput must already exist.");
            foreach (string protectedPath in new[] { assetsPath, Path.Combine(Path.GetDirectoryName(assetsPath), "Packages") })
            {
                if (outputPath.Equals(protectedPath, StringComparison.OrdinalIgnoreCase)
                    || outputPath.StartsWith(protectedPath + Path.DirectorySeparatorChar, StringComparison.OrdinalIgnoreCase))
                    throw new IOException("The bundle output must be outside the Unity project's Assets and Packages directories.");
            }

            for (DirectoryInfo directory = parent; directory != null; directory = directory.Parent)
            {
                if ((directory.Attributes & FileAttributes.ReparsePoint) != 0)
                    throw new IOException($"The bundle output traverses a symbolic link or junction at '{directory.FullName}'.");
            }
            string outputName = Path.GetFileName(outputPath);
            if (outputName.Equals(BundleName, StringComparison.OrdinalIgnoreCase)
                || outputName.Equals(BundleName + ".manifest", StringComparison.OrdinalIgnoreCase))
                throw new IOException($"Output directory name '{outputName}' conflicts with a generated bundle filename.");

            RequireMissingPath(outputPath);
            return outputPath;
        }

        private static void RequireMissingPath(string path)
        {
            try
            {
                File.GetAttributes(path);
            }
            catch (FileNotFoundException)
            {
                return;
            }
            catch (DirectoryNotFoundException)
            {
                return;
            }
            throw new IOException($"The bundle output already exists at '{path}'.");
        }

        private static string CreateAssetFolder(string parent, string name)
        {
            string folder = AssetDatabase.GUIDToAssetPath(AssetDatabase.CreateFolder(parent, name));
            if (string.IsNullOrEmpty(folder))
                throw new IOException($"Unity could not create temporary project folder '{parent}/{name}'.");
            return folder;
        }

        private static string GetArgument(string[] args, string name)
        {
            int index = Array.IndexOf(args, name);
            if (index < 0 || index + 1 >= args.Length || string.IsNullOrWhiteSpace(args[index + 1])
                || args[index + 1].StartsWith("-", StringComparison.Ordinal) || Array.LastIndexOf(args, name) != index)
                throw new ArgumentException($"Specify {name} <path> once.");
            return args[index + 1];
        }
    }
}
#endif
